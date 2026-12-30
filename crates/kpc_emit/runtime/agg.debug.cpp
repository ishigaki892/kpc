template <class T>
inline void kp_agg_sum_c(T& s, const T& x, kp_span sp) {
    s = kp_sum_step<T>(s, x, "sum", sp);
}
template <class T>
inline const T& kp_agg_got_c(const T& s, bool seen, bool is_max, kp_span sp) {
    if (!seen) {
        kp_fail(sp, "X0008", is_max ? "空のコレクションの max です" : "空のコレクションの min です");
    }
    return s;
}
