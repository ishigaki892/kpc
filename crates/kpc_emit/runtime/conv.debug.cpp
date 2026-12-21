inline std::size_t kp_len(i64 n, kp_span sp) {
    if (n < 0) {
        kp_fail(sp, "X0016", "長さが負です (" + std::to_string(n) + ")");
    }
    return (std::size_t)n;
}
inline i64 kp_to_i64_from_f64(double x, kp_span sp) {
    if (!(x > -9223372036854775809.0 && x < 9223372036854775808.0)) {
        kp_fail(sp, "X0007", "int に収まらない値です (" + std::to_string(x) + ")");
    }
    return (i64)x;
}
inline i64 kp_to_i64_from_f80(long double x, kp_span sp) {
    if (!(x > -9223372036854775809.0L && x < 9223372036854775808.0L)) {
        kp_fail(sp, "X0007", "int に収まらない値です (" + std::to_string((double)x) + ")");
    }
    return (i64)x;
}
inline i64 kp_to_i64_from_i128(i128 x, kp_span sp) {
    if (x < (i128)kp_INT_MIN || x > (i128)kp_INT_MAX) {
        kp_fail(sp, "X0007", "int に収まらない値です (i128 から int へ)");
    }
    return (i64)x;
}
inline i128 kp_to_i128_from_f64(double x, kp_span sp) {
    if (!(x > -1.7014118346046923e38 && x < 1.7014118346046923e38)) {
        kp_fail(sp, "X0007", "i128 に収まらない値です (" + std::to_string(x) + ")");
    }
    return (i128)x;
}
inline i128 kp_to_i128_from_f80(long double x, kp_span sp) {
    if (!(x > -1.7014118346046923e38L && x < 1.7014118346046923e38L)) {
        kp_fail(sp, "X0007", "i128 に収まらない値です (" + std::to_string((double)x) + ")");
    }
    return (i128)x;
}
inline char kp_to_char(i64 x, kp_span sp) {
    if (x < 0 || x > 255) {
        kp_fail(sp, "X0007", "char に収まらない値です (" + std::to_string(x) + ")");
    }
    return (char)(unsigned char)x;
}
inline int kp_to_int(i64 x, kp_span sp) {
    if (x < INT_MIN || x > INT_MAX) {
        kp_fail(sp, "X0015", "32bit の int に収まらない値です (" + std::to_string(x) + ")");
    }
    return (int)x;
}
