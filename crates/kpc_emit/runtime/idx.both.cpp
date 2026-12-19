template <class T>
inline std::vector<T> kp_slice_vec(const std::vector<T>& a, i64 l, i64 r) {
    return std::vector<T>(a.begin() + l, a.begin() + r);
}
template <class T>
inline std::vector<T> kp_slice_vec_incl(const std::vector<T>& a, i64 l, i64 r) {
    return std::vector<T>(a.begin() + l, a.begin() + (r + 1));
}
inline std::string kp_slice_str(const std::string& s, i64 l, i64 r) {
    return s.substr((std::size_t)l, (std::size_t)(r - l));
}
inline std::string kp_slice_str_incl(const std::string& s, i64 l, i64 r) {
    return s.substr((std::size_t)l, (std::size_t)(r - l + 1));
}
