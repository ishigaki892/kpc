inline std::vector<std::pair<i64, i64>> kp_factorize_c(i64 n, kp_span sp) {
    if (n < 1) {
        kp_fail(sp, "X0019", "factorize の引数は 1 以上でなければなりません (" + std::to_string(n) + ")");
    }
    return kp_factorize(n);
}
inline std::vector<i64> kp_divisors_c(i64 n, kp_span sp) {
    if (n < 1) {
        kp_fail(sp, "X0019", "divisors の引数は 1 以上でなければなりません (" + std::to_string(n) + ")");
    }
    return kp_divisors(n);
}
