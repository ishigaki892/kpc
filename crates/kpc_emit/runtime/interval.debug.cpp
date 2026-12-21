inline std::pair<i64, i64> kp_iv_get_c(const kp_interval_set& s, i64 x, kp_span sp) {
    if (!s.contains(x)) {
        kp_fail(sp, "X0009", std::to_string(x) + " を含む区間がありません");
    }
    return kp_iv_get(s, x);
}
inline i64 kp_iv_covered_len_c(const kp_interval_set& s, kp_span sp) {
    if (s.total > (i128)kp_INT_MAX) {
        kp_fail(sp, "X0003", "int のオーバーフローです (covered_len)");
    }
    return kp_iv_covered_len(s);
}
