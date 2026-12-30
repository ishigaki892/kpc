// 行ごとの実行回数（kpc build --profile だけ。提出用・デバッグ用には入らない）。
// 数は、時間切れのときに別のスレッドから読むので、レジスタに置かれないように書く。
extern u64 kp_prof_n[];
extern const int kp_prof_line[];
extern const int kp_prof_size;
inline void kp_prof_hit(int i) {
    __atomic_store_n(&kp_prof_n[i], __atomic_load_n(&kp_prof_n[i], __ATOMIC_RELAXED) + 1, __ATOMIC_RELAXED);
}
// 要素をなめる操作（a.insert(i, x) や x in a など）が触った要素の数。
struct kp_prof_scan {
    u64 calls, items;
};
struct kp_prof_where {
    int line;
    const char* op;
};
extern kp_prof_scan kp_prof_s[];
extern const kp_prof_where kp_prof_at[];
extern const int kp_prof_scans;
inline void kp_prof_add(int k, u64 n) {
    kp_prof_scan& s = kp_prof_s[k];
    __atomic_store_n(&s.calls, __atomic_load_n(&s.calls, __ATOMIC_RELAXED) + 1, __ATOMIC_RELAXED);
    __atomic_store_n(&s.items, __atomic_load_n(&s.items, __ATOMIC_RELAXED) + n, __ATOMIC_RELAXED);
}
// 全部の要素を触る操作に渡す入れ物
template <class C>
inline C&& kp_prof_all(int k, C&& c) {
    kp_prof_add(k, c.size());
    return static_cast<C&&>(c);
}
// i 番目から後ろをずらす操作に渡す配列
template <class C>
inline C&& kp_prof_tail(int k, C&& c, i64 i) {
    const i64 n = (i64)c.size();
    kp_prof_add(k, 0 <= i && i <= n ? (u64)(n - i) : (u64)n);
    return static_cast<C&&>(c);
}
// 新しく作った配列・文字列
template <class C>
inline C kp_prof_made(int k, C c) {
    kp_prof_add(k, c.size());
    return c;
}
// 前から探して r 番目で見つかった（無ければ全部を見た）
template <class C>
inline i64 kp_prof_found(int k, const C& c, i64 r) {
    const i64 n = (i64)c.size();
    kp_prof_add(k, 0 <= r && r < n ? (u64)(r + 1) : (u64)n);
    return r;
}
template <class C, class T>
inline bool kp_prof_in(int k, const C& c, const T& x) {
    const auto it = std::ranges::find(c, x);
    const bool hit = it != c.end();
    kp_prof_add(k, (u64)(it - c.begin()) + hit);
    return hit;
}
template <class C, class E>
inline bool kp_prof_in_eq(int k, const C& c, const typename C::value_type& x) {
    u64 n = 0;
    for (const typename C::value_type& y : c) {
        n++;
        if (E{}(y, x)) {
            kp_prof_add(k, n);
            return true;
        }
    }
    kp_prof_add(k, n);
    return false;
}
// s.contains(x)：文字列だけ数える（set・map は速い）
template <class C, class T>
inline bool kp_prof_has(int k, const C& c, const T& x) {
    if constexpr (std::is_same_v<C, std::string>) {
        const std::size_t r = c.find(x);
        kp_prof_add(k, r == std::string::npos ? c.size() : r + 1);
        return r != std::string::npos;
    } else {
        return c.contains(x);
    }
}
template <class T>
inline const T& kp_prof_text(int k, const T& s) {
    if constexpr (std::is_same_v<T, std::string>) {
        kp_prof_add(k, s.size());
    }
    return s;
}
// 結果を JSON で KPC_PROFILE_OUT のファイル（無ければ標準エラー出力）に書く。1 回だけ。
inline void kp_prof_dump(bool finished) {
    static std::atomic<bool> done{false};
    if (done.exchange(true)) {
        return;
    }
    std::map<int, u64> m;
    for (int i = 0; i < kp_prof_size; i++) {
        u64& c = m[kp_prof_line[i]];
        c = std::max(c, __atomic_load_n(&kp_prof_n[i], __ATOMIC_RELAXED));
    }
    const char* path = std::getenv("KPC_PROFILE_OUT");
    std::FILE* f = path != nullptr && *path != '\0' ? std::fopen(path, "w") : stderr;
    if (f == nullptr) {
        std::fprintf(stderr, "KPC_PROFILE_OUT に書けません: %s\n", path);
        return;
    }
    std::fprintf(f, "{\"version\":1,\"finished\":%s,\"lines\":[", finished ? "true" : "false");
    const char* sep = "";
    for (const auto& [line, count] : m) {
        std::fprintf(f, "%s{\"line\":%d,\"count\":%llu}", sep, line, count);
        sep = ",";
    }
    std::fprintf(f, "],\"scans\":[");
    std::map<std::pair<int, std::string>, std::pair<u64, u64>> t;
    for (int i = 0; i < kp_prof_scans; i++) {
        std::pair<u64, u64>& c = t[{kp_prof_at[i].line, kp_prof_at[i].op}];
        c.first += __atomic_load_n(&kp_prof_s[i].calls, __ATOMIC_RELAXED);
        c.second += __atomic_load_n(&kp_prof_s[i].items, __ATOMIC_RELAXED);
    }
    sep = "";
    for (const auto& [at, c] : t) {
        if (c.first > 0) {
            std::fprintf(f, "%s{\"line\":%d,\"op\":\"%s\",\"calls\":%llu,\"items\":%llu}", sep, at.first,
                         at.second.c_str(), c.first, c.second);
            sep = ",";
        }
    }
    std::fprintf(f, "]}\n");
    if (f != stderr) {
        std::fclose(f);
    }
}
// KPC_PROFILE_LIMIT_MS を過ぎたら、そこまでの回数を書いて終了コード 124 で止まる。
struct kp_prof_guard {
    kp_prof_guard() {
        const char* s = std::getenv("KPC_PROFILE_LIMIT_MS");
        const long long ms = s != nullptr ? std::atoll(s) : 0;
        if (ms > 0) {
            std::thread([ms] {
                std::this_thread::sleep_for(std::chrono::milliseconds(ms));
                kp_prof_dump(false);
                std::_Exit(124);
            }).detach();
        }
    }
    ~kp_prof_guard() {
        kp_prof_dump(true);
    }
};
