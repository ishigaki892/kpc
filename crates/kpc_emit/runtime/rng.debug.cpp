inline i64 kp_rand_c(i64 lo, i64 hi, kp_span sp) {
    if (lo > hi) {
        kp_fail(sp, "X0019", "rand の範囲が空です (" + std::to_string(lo) + " > " + std::to_string(hi) + ")");
    }
    return kp_rand(lo, hi);
}
template <class T>
inline T kp_rand_choice_c(const std::vector<T>& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空の配列から rand_choice しました");
    }
    return kp_rand_choice<T>(a);
}
