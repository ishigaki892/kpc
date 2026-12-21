// 再帰の深さ（仕様書「デバッグ実行」）：利用者の関数の先頭で数え、10^5 を超えたら 1 回だけ警告する。
inline i64 kp_depth = 0;
inline bool kp_depth_warned = false;
struct kp_depth_guard {
    explicit kp_depth_guard(kp_span sp) {
        kp_depth += 1;
        if (kp_depth > 100000 && !kp_depth_warned) {
            kp_depth_warned = true;
            kp_warn(sp, "X1002", "再帰の深さが 10^5 を超えました（@stack でスタックを広げられます）");
        }
    }
    ~kp_depth_guard() {
        kp_depth -= 1;
    }
    kp_depth_guard(const kp_depth_guard&) = delete;
    kp_depth_guard& operator=(const kp_depth_guard&) = delete;
};
