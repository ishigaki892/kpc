inline i64 kp_isqrt_i64_c(i64 n, kp_span sp) {
    if (n < 0) {
        kp_fail(sp, "isqrt の引数が負です (" + std::to_string(n) + ")");
    }
    return kp_isqrt_i64(n);
}
