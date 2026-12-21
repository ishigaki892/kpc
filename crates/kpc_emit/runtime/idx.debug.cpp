inline i64 kp_idx(i64 i, std::size_t n, kp_span sp) {
    if (i < 0 || (u64)i >= (u64)n) {
        kp_fail(sp, "X0001", "添字 " + std::to_string(i) + " が範囲外です (len = " + std::to_string(n) + ")");
    }
    return i;
}
inline void kp_slice_check(i64 l, i64 r, std::size_t n, kp_span sp) {
    if (l < 0 || r < l || (u64)r > (u64)n) {
        kp_fail(sp, "X0002", "スライス " + std::to_string(l) + ".." + std::to_string(r) + " が範囲外です (len = " + std::to_string(n) + ")");
    }
}
inline void kp_slice_check_incl(i64 l, i64 r, std::size_t n, kp_span sp) {
    if (l < 0 || (u64)l > (u64)n || r < l - 1 || (r >= 0 && (u64)r >= (u64)n)) {
        kp_fail(sp, "X0002", "スライス " + std::to_string(l) + "..=" + std::to_string(r) + " が範囲外です (len = " + std::to_string(n) + ")");
    }
}
template <class T>
inline std::vector<T> kp_slice_vec_c(const std::vector<T>& a, i64 l, i64 r, kp_span sp) {
    kp_slice_check(l, r, a.size(), sp);
    return kp_slice_vec<T>(a, l, r);
}
template <class T>
inline std::vector<T> kp_slice_vec_incl_c(const std::vector<T>& a, i64 l, i64 r, kp_span sp) {
    kp_slice_check_incl(l, r, a.size(), sp);
    return kp_slice_vec_incl<T>(a, l, r);
}
inline std::string kp_slice_str_c(const std::string& s, i64 l, i64 r, kp_span sp) {
    kp_slice_check(l, r, s.size(), sp);
    return kp_slice_str(s, l, r);
}
inline std::string kp_slice_str_incl_c(const std::string& s, i64 l, i64 r, kp_span sp) {
    kp_slice_check_incl(l, r, s.size(), sp);
    return kp_slice_str_incl(s, l, r);
}
