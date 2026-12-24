// 構築前の ACL の変数（optional が空）の使用（C++出力 3.4）。
template <class T>
inline T& kp_opt_get(std::optional<T>& x, kp_span sp) {
    if (!x.has_value()) {
        kp_fail(sp, "X0018", "まだ作っていないセグ木を使っています");
    }
    return *x;
}
// ACL の assert に落ちたとき、呼び出した .kp の行と渡した位置を出す（C++出力 8.4）。
// ACL を呼ぶ直前に位置を覚えておき、assert の失敗を受ける関数をここで定義して差し替える。
inline kp_span kp_acl_at_sp{0, 0};
inline i64 kp_acl_vals[4];
inline int kp_acl_cnt = 0;
inline void kp_acl_at_c(kp_span sp) {
    kp_acl_at_sp = sp;
    kp_acl_cnt = 0;
}
inline int kp_acl_int(i64 x, i64 i, i64 n, kp_span sp) {
    int r = kp_to_int(x, sp);
    kp_acl_at_sp = sp;
    kp_acl_vals[i] = x;
    kp_acl_cnt = (int)n;
    return r;
}
inline int kp_acl_size(i64 x, kp_span sp) {
    if (x < 0) {
        kp_fail(sp, "X0016", "大きさ " + std::to_string(x) + " が負です");
    }
    return kp_to_int(x, sp);
}
[[noreturn]] inline void kp_acl_assert(const char* func, const char* expr) {
    std::string m = std::string("ACL に渡した値が範囲外です (") + func;
    for (int i = 0; i < kp_acl_cnt; i++) {
        m += (i == 0 ? " に " : ", ") + std::to_string(kp_acl_vals[i]);
    }
    kp_span sp = kp_acl_at_sp;
    kp_fail(sp, "X0021", m + "。満たすべき条件: " + expr + ")");
}
#if defined(__APPLE__)
extern "C" [[noreturn]] void __assert_rtn(const char* func, const char*, int, const char* expr) {
    kp_acl_assert(func, expr);
}
#elif defined(__GLIBC__)
extern "C" [[noreturn]] void __assert_fail(const char* expr, const char*, unsigned int, const char* func) noexcept {
    kp_acl_assert(func, expr);
}
#endif
// 和が int に収まるかを調べる。デバッグ用の fenwick は i128 で持つ。
inline i64 kp_fenwick_sum(atcoder::fenwick_tree<i128>& t, int l, int r, kp_span sp) {
    i128 s = t.sum(l, r);
    if (s < kp_INT_MIN || s > kp_INT_MAX) {
        kp_fail(sp, "X0003", "int のオーバーフローです (fenwick の sum)");
    }
    return (i64)s;
}
