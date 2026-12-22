// 行ごとの実行回数（kpc build --profile だけ。提出用・デバッグ用には入らない）。
// 数は、時間切れのときに別のスレッドから読むので、レジスタに置かれないように書く。
extern u64 kp_prof_n[];
extern const int kp_prof_line[];
extern const int kp_prof_size;
inline void kp_prof_hit(int i) {
    __atomic_store_n(&kp_prof_n[i], __atomic_load_n(&kp_prof_n[i], __ATOMIC_RELAXED) + 1, __ATOMIC_RELAXED);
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
