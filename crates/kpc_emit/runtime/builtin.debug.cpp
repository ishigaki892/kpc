template <class T, class C>
inline T kp_max_vec_c(const C& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "空のコレクションの max です");
    }
    return kp_max_vec<T, C>(a);
}
template <class T, class C>
inline T kp_min_vec_c(const C& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "空のコレクションの min です");
    }
    return kp_min_vec<T, C>(a);
}
template <class T, class C, class L>
inline T kp_max_by_c(const C& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "空のコレクションの max です");
    }
    return kp_max_by<T, C, L>(a);
}
template <class T, class C, class L>
inline T kp_min_by_c(const C& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "空のコレクションの min です");
    }
    return kp_min_by<T, C, L>(a);
}
template <class T, class C>
inline T kp_sum_coll_c(const C& a, kp_span sp) {
    T s = 0;
    for (const T& x : a) {
        if constexpr (std::is_same_v<T, i64> || std::is_same_v<T, i128>) {
            if (__builtin_add_overflow(s, x, &s)) {
                kp_fail(sp, "整数のオーバーフローです (sum)");
            }
        } else {
            s += x;
        }
    }
    return s;
}
