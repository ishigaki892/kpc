// 構築前の ACL の変数（optional が空）の使用（C++出力 3.4）。
template <class T>
inline T& kp_opt_get(std::optional<T>& x, kp_span sp) {
    if (!x.has_value()) {
        kp_fail(sp, "X0018", "まだ作っていないセグ木を使っています");
    }
    return *x;
}
