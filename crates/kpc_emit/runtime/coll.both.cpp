template <class T>
inline T kp_vec_pop(std::vector<T>& a) {
    T x = std::move(a.back());
    a.pop_back();
    return x;
}
template <class T>
inline bool kp_chmin(T& a, const T& b) {
    if (b < a) {
        a = b;
        return true;
    }
    return false;
}
template <class T>
inline bool kp_chmax(T& a, const T& b) {
    if (a < b) {
        a = b;
        return true;
    }
    return false;
}
template <class T, class C>
inline bool kp_chmin_by(T& a, const T& b) {
    if (C{}(b, a)) {
        a = b;
        return true;
    }
    return false;
}
template <class T, class C>
inline bool kp_chmax_by(T& a, const T& b) {
    if (C{}(a, b)) {
        a = b;
        return true;
    }
    return false;
}
template <class C, class T>
inline bool kp_contains(const C& c, const T& x) {
    return std::find(c.begin(), c.end(), x) != c.end();
}
