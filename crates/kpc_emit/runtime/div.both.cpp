inline i64 kp_floor_div_i64(i64 a, i64 b) {
    if (b == -1) {
        return (i64)(0ULL - (u64)a);
    }
    i64 q = a / b;
    if (a % b != 0 && ((a < 0) != (b < 0))) {
        q -= 1;
    }
    return q;
}
inline i64 kp_ceil_div_i64(i64 a, i64 b) {
    if (b == -1) {
        return (i64)(0ULL - (u64)a);
    }
    i64 q = a / b;
    if (a % b != 0 && ((a < 0) == (b < 0))) {
        q += 1;
    }
    return q;
}
inline i64 kp_mod_floor_i64(i64 a, i64 b) {
    if (b == -1) {
        return 0;
    }
    i64 r = a % b;
    if (r != 0 && ((r < 0) != (b < 0))) {
        r += b;
    }
    return r;
}
inline i128 kp_floor_div_i128(i128 a, i128 b) {
    if (b == -1) {
        return (i128)((u128)0 - (u128)a);
    }
    i128 q = a / b;
    if (a % b != 0 && ((a < 0) != (b < 0))) {
        q -= 1;
    }
    return q;
}
inline i128 kp_ceil_div_i128(i128 a, i128 b) {
    if (b == -1) {
        return (i128)((u128)0 - (u128)a);
    }
    i128 q = a / b;
    if (a % b != 0 && ((a < 0) == (b < 0))) {
        q += 1;
    }
    return q;
}
inline i128 kp_mod_floor_i128(i128 a, i128 b) {
    if (b == -1) {
        return 0;
    }
    i128 r = a % b;
    if (r != 0 && ((r < 0) != (b < 0))) {
        r += b;
    }
    return r;
}
