inline void kp_memo_size_check(std::initializer_list<i64> ns, kp_span sp) {
    i64 total = 1;
    for (i64 n : ns) {
        if (n < 0) {
            kp_fail(sp, "X0013", "memo の大きさ " + std::to_string(n) + " が負です");
        }
        if (n != 0 && total > (i64)1e18 / n) {
            kp_fail(sp, "X0013", "memo の大きさが大きすぎます");
        }
        total *= n;
    }
}
template <class V>
inline void kp_memo_alloc1_c(kp_memo_arr<V>& m, i64 a, kp_span sp) {
    kp_memo_size_check({a}, sp);
    kp_memo_alloc1<V>(m, a);
}
template <class V>
inline void kp_memo_alloc2_c(kp_memo_arr<V>& m, i64 a, i64 b, kp_span sp) {
    kp_memo_size_check({a, b}, sp);
    kp_memo_alloc2<V>(m, a, b);
}
template <class V>
inline void kp_memo_alloc3_c(kp_memo_arr<V>& m, i64 a, i64 b, i64 c, kp_span sp) {
    kp_memo_size_check({a, b, c}, sp);
    kp_memo_alloc3<V>(m, a, b, c);
}
inline void kp_memo_dim_check(i64 i, i64 n, kp_span sp) {
    if (i < 0 || i >= n) {
        kp_fail(sp, "X0013", "memo の添字 " + std::to_string(i) + " が範囲外です (大きさ " + std::to_string(n) + ")");
    }
}
template <class V>
inline std::size_t kp_memo_idx1_c(const kp_memo_arr<V>& m, i64 i, kp_span sp) {
    kp_memo_dim_check(i, m.n0, sp);
    return kp_memo_idx1<V>(m, i);
}
template <class V>
inline std::size_t kp_memo_idx2_c(const kp_memo_arr<V>& m, i64 i, i64 j, kp_span sp) {
    kp_memo_dim_check(i, m.n0, sp);
    kp_memo_dim_check(j, m.n1, sp);
    return kp_memo_idx2<V>(m, i, j);
}
template <class V>
inline std::size_t kp_memo_idx3_c(const kp_memo_arr<V>& m, i64 i, i64 j, i64 k, kp_span sp) {
    kp_memo_dim_check(i, m.n0, sp);
    kp_memo_dim_check(j, m.n1, sp);
    kp_memo_dim_check(k, m.n2, sp);
    return kp_memo_idx3<V>(m, i, j, k);
}
