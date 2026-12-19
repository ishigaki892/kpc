inline i64 kp_ipow_i64(i64 a, i64 b) {
    i64 r = 1;
    while (b > 0) {
        if (b & 1) {
            r *= a;
        }
        b >>= 1;
        if (b > 0) {
            a *= a;
        }
    }
    return r;
}
inline i128 kp_ipow_i128(i128 a, i64 b) {
    i128 r = 1;
    while (b > 0) {
        if (b & 1) {
            r *= a;
        }
        b >>= 1;
        if (b > 0) {
            a *= a;
        }
    }
    return r;
}
