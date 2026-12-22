// watch した変数の値の移り変わり（kpc build --trace だけ。提出用・デバッグ用には入らない）。
// すべての文の前で、登録された変数を前に書いた値と見比べ、変わっていれば 1 行の JSON で書く。
constexpr int kp_trace_max_records = 10000;
constexpr long long kp_trace_max_bytes = 16LL << 20;
constexpr int kp_trace_max_items = 2000;
// 今書いている値で、あと何要素書けるか。足りずに省いたら cut
inline int kp_json_left = 0;
inline bool kp_json_cut = false;
// 次の要素を書く前に呼ぶ。上限に達していれば真
inline bool kp_json_stop(std::string& s, bool& first) {
    if (kp_json_left <= 0) {
        kp_json_cut = true;
        return true;
    }
    if (!first) {
        s += ',';
    }
    first = false;
    return false;
}
// 2^53 を超える整数は、読む側の double で崩れるので文字列にする
inline void kp_json_i128(std::string& s, const i128& x) {
    kp_json_left--;
    const bool big = x > ((i128)1 << 53) || x < -((i128)1 << 53);
    u128 v = x < 0 ? -(u128)x : (u128)x;
    std::string d;
    do {
        d += (char)('0' + (int)(v % 10));
        v /= 10;
    } while (v > 0);
    if (x < 0) {
        d += '-';
    }
    std::reverse(d.begin(), d.end());
    s += big ? "\"" + d + "\"" : d;
}
inline void kp_json_int(std::string& s, const i64& x) {
    kp_json_i128(s, x);
}
inline void kp_json_f80(std::string& s, const long double& x) {
    kp_json_left--;
    if (std::isnan(x)) {
        s += "\"nan\"";
    } else if (std::isinf(x)) {
        s += x > 0 ? "\"inf\"" : "\"-inf\"";
    } else {
        char b[64];
        std::snprintf(b, sizeof b, "%.15Lg", x);
        s += b;
    }
}
inline void kp_json_float(std::string& s, const double& x) {
    kp_json_f80(s, x);
}
inline void kp_json_bool(std::string& s, const bool& x) {
    kp_json_left--;
    s += x ? "true" : "false";
}
// [bool] の要素（C++ では char）
inline void kp_json_cbool(std::string& s, const char& x) {
    kp_json_bool(s, x != 0);
}
template <class T>
void kp_json_mint(std::string& s, const T& x) {
    kp_json_int(s, x.val());
}
// 正しい UTF-8 の 1 文字の長さ。正しくなければ 0
inline std::size_t kp_utf8_len(const std::string& x, std::size_t i) {
    const unsigned char c = (unsigned char)x[i];
    const std::size_t n = c < 0x80 ? 1 : c >= 0xc2 && c < 0xe0 ? 2 : c >= 0xe0 && c < 0xf0 ? 3 : c >= 0xf0 && c < 0xf5 ? 4 : 0;
    if (n == 0 || i + n > x.size()) {
        return 0;
    }
    for (std::size_t k = 1; k < n; k++) {
        if (((unsigned char)x[i + k] & 0xc0) != 0x80) {
            return 0;
        }
    }
    const unsigned char d = n > 1 ? (unsigned char)x[i + 1] : 0;
    const bool bad = (c == 0xe0 && d < 0xa0) || (c == 0xed && d >= 0xa0) || (c == 0xf0 && d < 0x90) || (c == 0xf4 && d >= 0x90);
    return bad ? 0 : n;
}
inline void kp_json_str(std::string& s, const std::string& x) {
    kp_json_left--;
    s += '"';
    std::size_t i = 0;
    while (i < x.size()) {
        if (i >= (std::size_t)kp_trace_max_items) {
            kp_json_cut = true;
            break;
        }
        const std::size_t n = kp_utf8_len(x, i);
        const unsigned char c = (unsigned char)x[i];
        if (n == 0) {
            s += "\\ufffd";
        } else if (c < 0x20 || c == '"' || c == '\\') {
            char b[8];
            std::snprintf(b, sizeof b, "\\u%04x", (unsigned)c);
            s += b;
        } else {
            s.append(x, i, n);
        }
        i += std::max<std::size_t>(n, 1);
    }
    s += '"';
}
inline void kp_json_char(std::string& s, const char& x) {
    kp_json_str(s, std::string(1, x));
}
// 短い順・辞書順（0 以上の整数なら小さい順）に並べて書く
inline void kp_json_sorted(std::string& s, std::vector<std::string>& v) {
    std::sort(v.begin(), v.end(), [](const std::string& a, const std::string& b) {
        return a.size() != b.size() ? a.size() < b.size() : a < b;
    });
    s += '[';
    bool first = true;
    for (const std::string& e : v) {
        if (kp_json_stop(s, first)) {
            break;
        }
        kp_json_left--;
        s += e;
    }
    kp_json_left -= first;
    s += ']';
}
// priority_queue の中の配列
template <class Q>
struct kp_heap_items : Q {
    static const typename Q::container_type& get(const Q& q) {
        return q.*(&kp_heap_items::c);
    }
};
// セグ木の長さを max_right で知るための、いつも真の条件
template <class S>
struct kp_json_yes {
    bool operator()(const S&) const {
        return true;
    }
};
// 見る変数 1 つの登録
struct kp_watch_base {
    int site;
    virtual void write(std::string& s) const = 0;
    explicit kp_watch_base(int i) : site(i) {}
    kp_watch_base(const kp_watch_base&) = delete;
    kp_watch_base& operator=(const kp_watch_base&) = delete;
    void open(const std::string& name, const std::string& type, const std::string& view, int line);
    void close();
protected:
    ~kp_watch_base() = default;
};
// watch の書いてある場所 1 つ。再帰で重なったら一番内側の変数を見る
struct kp_trace_site {
    int id;
    std::vector<const kp_watch_base*> live;
    std::string last;
};
struct kp_trace_state {
    std::FILE* out = stderr;
    bool on = false;
    bool busy = false;
    int line = 0;
    long long step = 0;
    long long bytes = 0;
    int records = 0;
    std::map<int, int> index;
    std::vector<kp_trace_site> sites;
};
// 終了時にも読むので、破棄しない
inline kp_trace_state& kp_trace() {
    static kp_trace_state* const p = new kp_trace_state();
    return *p;
}
// 1 行書く。途中で落ちても残るように毎回流す
inline void kp_trace_put(const std::string& s) {
    kp_trace_state& t = kp_trace();
    std::fputs((s + "\n").c_str(), t.out);
    std::fflush(t.out);
    t.bytes += (long long)s.size() + 1;
}
inline void kp_trace_end(const char* why) {
    if (kp_trace().on) {
        kp_trace_put(std::string("{\"end\":\"") + why + "\"}");
        kp_trace().on = false;
    }
}
inline void kp_trace_look(kp_trace_site& w) {
    kp_trace_state& t = kp_trace();
    if (!t.on || w.live.empty()) {
        return;
    }
    std::string s;
    kp_json_left = kp_trace_max_items;
    kp_json_cut = false;
    w.live.back()->write(s);
    if (s == w.last) {
        return;
    }
    w.last = s;
    std::string r = "{\"step\":" + std::to_string(t.step) + ",\"line\":" + std::to_string(t.line) + ",\"var\":" + std::to_string(w.id) + ",\"value\":" + s;
    if (kp_json_cut) {
        r += ",\"cut\":true";
    }
    r += '}';
    if (t.records >= kp_trace_max_records || t.bytes + (long long)r.size() > kp_trace_max_bytes) {
        kp_trace_end("limit");
        return;
    }
    t.records++;
    kp_trace_put(r);
}
// 値を読む間に動く利用者の関数（セグ木の演算など）の文は数えない
inline void kp_trace_check() {
    kp_trace_state& t = kp_trace();
    if (!t.on || t.busy) {
        return;
    }
    t.busy = true;
    for (kp_trace_site& w : t.sites) {
        kp_trace_look(w);
    }
    t.busy = false;
}
// 文の前。前の文までの変化を、その文の行で書く
inline void kp_trace_step(int line) {
    kp_trace_state& t = kp_trace();
    if (!t.on || t.busy) {
        return;
    }
    kp_trace_check();
    t.step++;
    t.line = line;
}
inline void kp_trace_start() {
    kp_trace_state& t = kp_trace();
    const char* path = std::getenv("KPC_TRACE_OUT");
    if (path != nullptr && *path != '\0') {
        t.out = std::fopen(path, "w");
        if (t.out == nullptr) {
            std::fprintf(stderr, "KPC_TRACE_OUT に書けません: %s\n", path);
            return;
        }
    }
    t.on = true;
    kp_trace_put("{\"version\":1}");
    // 実行時エラーなどで途中で終わったとき
    std::atexit([] {
        kp_trace_check();
        kp_trace_end("stopped");
    });
}
inline void kp_trace_finish() {
    kp_trace_check();
    kp_trace_end("finished");
}
// 関数の中にいる間。戻ったら、呼び出した文の行に戻す
struct kp_trace_frame {
    int line = kp_trace().line;
    kp_trace_frame() = default;
    kp_trace_frame(const kp_trace_frame&) = delete;
    kp_trace_frame& operator=(const kp_trace_frame&) = delete;
    ~kp_trace_frame() {
        kp_trace_check();
        kp_trace().line = line;
    }
};
inline void kp_watch_base::open(const std::string& name, const std::string& type, const std::string& view, int line) {
    kp_trace_state& t = kp_trace();
    if (t.busy) {
        site = -1;
        return;
    }
    const auto [it, fresh] = t.index.try_emplace(site, (int)t.sites.size());
    if (fresh) {
        t.sites.push_back(kp_trace_site{it->second, {}, ""});
        if (t.on) {
            std::string s = "{\"var\":" + std::to_string(it->second) + ",\"name\":";
            kp_json_str(s, name);
            s += ",\"type\":";
            kp_json_str(s, type);
            s += ",\"view\":";
            kp_json_str(s, view);
            kp_trace_put(s + ",\"line\":" + std::to_string(line) + "}");
        }
    }
    t.sites[(std::size_t)it->second].live.push_back(this);
    kp_trace_check();
}
inline void kp_watch_base::close() {
    if (site < 0) {
        return;
    }
    kp_trace_check();
    std::vector<const kp_watch_base*>& v = kp_trace().sites[(std::size_t)kp_trace().index[site]].live;
    v.erase(std::find(v.begin(), v.end(), this));
}
template <class T>
struct kp_watch final : kp_watch_base {
    const T* p;
    void (*f)(std::string&, const T&);
    kp_watch(int i, const std::string& name, const std::string& type, const std::string& view, int line, const T* q, void (*g)(std::string&, const T&)) : kp_watch_base(i), p(q), f(g) {
        open(name, type, view, line);
    }
    ~kp_watch() {
        close();
    }
    void write(std::string& s) const override {
        f(s, *p);
    }
};
// まだ作っていないかもしれないセグ木
template <class T>
struct kp_watch_opt final : kp_watch_base {
    const std::optional<T>* p;
    void (*f)(std::string&, const T&);
    kp_watch_opt(int i, const std::string& name, const std::string& type, const std::string& view, int line, const std::optional<T>* q, void (*g)(std::string&, const T&)) : kp_watch_base(i), p(q), f(g) {
        open(name, type, view, line);
    }
    ~kp_watch_opt() {
        close();
    }
    void write(std::string& s) const override {
        if (p->has_value()) {
            f(s, **p);
        } else {
            s += "null";
        }
    }
};
