template <class T>
inline T kp_vec_pop_c(std::vector<T>& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "空の配列から pop しました");
    }
    return kp_vec_pop<T>(a);
}
