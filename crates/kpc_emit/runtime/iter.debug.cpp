template <class T>
inline kp_combinations<T> kp_make_combinations_c(const std::vector<T>& a, i64 k, kp_span sp) {
    if (k < 0) {
        kp_fail(sp, "X0016", "combinations の個数が負です (" + std::to_string(k) + ")");
    }
    return kp_make_combinations<T>(a, k);
}
inline kp_subsets kp_make_subsets_c(i64 n, kp_span sp) {
    if (n < 0 || n > 62) {
        kp_fail(sp, "X0019", "subsets の引数は 0 以上 62 以下でなければなりません (" + std::to_string(n) + ")");
    }
    return kp_make_subsets(n);
}
inline i64 kp_windows_count_c(i64 n, i64 k, kp_span sp) {
    if (k < 1) {
        kp_fail(sp, "X0019", "windows の長さは 1 以上でなければなりません (" + std::to_string(k) + ")");
    }
    return kp_windows_count(n, k);
}
