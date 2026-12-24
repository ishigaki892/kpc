inline kp_range kp_range_step_c(kp_range r, i64 k, kp_span sp) {
    if (k <= 0) {
        kp_fail(sp, "X0012", "step の幅は 1 以上です (k = " + std::to_string(k) + ")");
    }
    return kp_range_step(r, k);
}
inline i64 kp_range_len_c(const kp_range& r, kp_span sp) {
    if (r.count > (i128)kp_INT_MAX) {
        kp_fail(sp, "X0003", "範囲の要素数が int に収まりません");
    }
    return kp_range_len(r);
}
inline i64 kp_range_sum_c(const kp_range& r, kp_span sp) {
    if (r.count == 0) {
        return 0;
    }
    i128 last = (i128)r.first + (r.count - 1) * r.step;
    i128 a = (i128)r.first + last;
    i128 s;
    if (__builtin_mul_overflow(a, r.count, &s) || s / 2 < (i128)kp_INT_MIN || s / 2 > (i128)kp_INT_MAX) {
        kp_fail(sp, "X0003", "int のオーバーフローです (sum)");
    }
    return (i64)(s / 2);
}
inline kp_range kp_range_excl_c(i64 l, i64 r, kp_span sp) {
    if (l > r) {
        kp_fail(sp, "X0021", "区間 " + std::to_string(l) + ".." + std::to_string(r) + " は左端が右端より大きいです");
    }
    return kp_range_excl(l, r);
}
inline kp_range kp_range_incl_c(i64 l, i64 r, kp_span sp) {
    if ((i128)l > (i128)r + 1) {
        kp_fail(sp, "X0021", "区間 " + std::to_string(l) + "..=" + std::to_string(r) + " は左端が右端より大きいです");
    }
    return kp_range_incl(l, r);
}
inline kp_range kp_range_contig_c(const kp_range& r, kp_span sp) {
    if (r.step != 1) {
        kp_fail(sp, "X0012", "歩幅が 1 でない範囲は区間として渡せません");
    }
    return r;
}
