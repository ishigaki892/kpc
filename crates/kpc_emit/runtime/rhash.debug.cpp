inline i64 kp_rh_get_c(const kp_rolling_hash& h, i64 l, i64 r, kp_span sp) {
    if (l < r && (l < 0 || r > h.size())) {
        kp_fail(sp, "X0002", "ハッシュの区間 " + std::to_string(l) + ".." + std::to_string(r) + " が範囲外です (len = " + std::to_string(h.size()) + ")");
    }
    return kp_rh_get(h, l, r);
}
inline i64 kp_rh_lcp_c(const kp_rolling_hash& h, i64 i, i64 j, kp_span sp) {
    i64 k = i < 0 || i > h.size() ? i : j;
    if (k < 0 || k > h.size()) {
        kp_fail(sp, "X0001", "lcp の位置 " + std::to_string(k) + " が範囲外です (len = " + std::to_string(h.size()) + ")");
    }
    return kp_rh_lcp(h, i, j);
}
