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
