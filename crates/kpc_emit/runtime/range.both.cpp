struct kp_range {
    i64 first;
    i128 step;
    i128 count;
};
inline kp_range kp_range_excl(i64 l, i64 r) {
    i128 c = (i128)r - (i128)l;
    if (c < 0) {
        c = 0;
    }
    return kp_range{l, 1, c};
}
inline kp_range kp_range_incl(i64 l, i64 r) {
    i128 c = (i128)r - (i128)l + 1;
    if (c < 0) {
        c = 0;
    }
    return kp_range{l, 1, c};
}
inline kp_range kp_range_norm(kp_range r) {
    if (r.count <= 1) {
        r.step = 1;
    }
    if (r.count < 0) {
        r.count = 0;
    }
    return r;
}
inline kp_range kp_range_rev(kp_range r) {
    if (r.count <= 1) {
        return r;
    }
    return kp_range{(i64)((i128)r.first + (r.count - 1) * r.step), -r.step, r.count};
}
inline kp_range kp_range_step(kp_range r, i64 k) {
    if (r.count <= 1) {
        return r;
    }
    return kp_range_norm(kp_range{r.first, r.step * (i128)k, (r.count + k - 1) / k});
}
inline bool kp_range_contains(const kp_range& r, i64 x) {
    i128 d = (i128)x - (i128)r.first;
    if (d % r.step != 0) {
        return false;
    }
    i128 q = d / r.step;
    return q >= 0 && q < r.count;
}
inline i64 kp_range_len(const kp_range& r) {
    return (i64)r.count;
}
inline i64 kp_range_at(const kp_range& r, i64 i) {
    return (i64)((i128)r.first + (i128)i * r.step);
}
inline i64 kp_range_sum(const kp_range& r) {
    if (r.count == 0) {
        return 0;
    }
    i128 last = (i128)r.first + (r.count - 1) * r.step;
    return (i64)(((i128)r.first + last) * r.count / 2);
}
// 連続する範囲（歩幅 1）の両端。セグ木の prod(l..r) に使う。
inline kp_range kp_range_contig(const kp_range& r) {
    return r;
}
inline i64 kp_range_lo(const kp_range& r) {
    return r.first;
}
inline i64 kp_range_hi(const kp_range& r) {
    return (i64)((i128)r.first + r.count);
}
