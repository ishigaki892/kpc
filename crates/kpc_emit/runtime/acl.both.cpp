// ACL の値を言語の表現に直す（C++出力 8.4）。言語の int は i64、[bool] は std::vector<char>。
inline std::vector<i64> kp_v_int_to_i64(const std::vector<int>& a) {
    return std::vector<i64>(a.begin(), a.end());
}
inline std::vector<int> kp_v_i64_to_int(const std::vector<i64>& a) {
    return std::vector<int>(a.begin(), a.end());
}
inline std::vector<std::vector<i64>> kp_vv_int_to_i64(const std::vector<std::vector<int>>& a) {
    std::vector<std::vector<i64>> r;
    r.reserve(a.size());
    for (const std::vector<int>& x : a) {
        r.push_back(kp_v_int_to_i64(x));
    }
    return r;
}
inline std::vector<char> kp_v_bool_to_char(const std::vector<bool>& a) {
    return std::vector<char>(a.begin(), a.end());
}
inline std::vector<bool> kp_v_char_to_bool(const std::vector<char>& a) {
    return std::vector<bool>(a.begin(), a.end());
}
