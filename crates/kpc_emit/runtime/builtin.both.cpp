template <class T, class C>
inline T kp_max_vec(const C& a) {
    return *std::max_element(a.begin(), a.end());
}
template <class T, class C>
inline T kp_min_vec(const C& a) {
    return *std::min_element(a.begin(), a.end());
}
template <class T, class C, class L>
inline T kp_max_by(const C& a) {
    return *std::max_element(a.begin(), a.end(), L{});
}
template <class T, class C, class L>
inline T kp_min_by(const C& a) {
    return *std::min_element(a.begin(), a.end(), L{});
}
template <class T, class C>
inline T kp_sum_coll(const C& a) {
    T s = 0;
    for (const T& x : a) {
        s += x;
    }
    return s;
}
template <class C, class L>
inline C kp_sorted(C a) {
    std::sort(a.begin(), a.end(), L{});
    return a;
}
template <class T>
inline std::vector<T> kp_prefix(const std::vector<T>& a) {
    std::vector<T> r(a.size() + 1);
    for (std::size_t i = 0; i < a.size(); i++) {
        r[i + 1] = r[i] + a[i];
    }
    return r;
}
inline bool kp_all_vec_bool(const std::vector<char>& a) {
    for (char x : a) {
        if (!x) {
            return false;
        }
    }
    return true;
}
inline bool kp_any_vec_bool(const std::vector<char>& a) {
    for (char x : a) {
        if (x) {
            return true;
        }
    }
    return false;
}
template <class T, class L>
inline i64 kp_lower_bound(const std::vector<T>& a, const T& x) {
    return (i64)(std::lower_bound(a.begin(), a.end(), x, L{}) - a.begin());
}
template <class T, class L>
inline i64 kp_upper_bound(const std::vector<T>& a, const T& x) {
    return (i64)(std::upper_bound(a.begin(), a.end(), x, L{}) - a.begin());
}
inline const std::string& kp_yesno(bool c) {
    static const std::string y(kp_yes_str);
    static const std::string n(kp_no_str);
    return c ? y : n;
}
struct kp_less_char {
    bool operator()(char a, char b) const {
        return (unsigned char)a < (unsigned char)b;
    }
};
template <class T, class L>
inline std::pair<std::vector<i64>, std::vector<T>> kp_compress(const std::vector<T>& a) {
    std::vector<T> v = a;
    std::sort(v.begin(), v.end(), L{});
    std::size_t k = 0;
    for (std::size_t i = 0; i < v.size(); i++) {
        if (k == 0 || L{}(v[k - 1], v[i])) {
            v[k++] = v[i];
        }
    }
    v.resize(k);
    std::vector<i64> idx(a.size());
    for (std::size_t i = 0; i < a.size(); i++) {
        idx[i] = (i64)(std::lower_bound(v.begin(), v.end(), a[i], L{}) - v.begin());
    }
    return {idx, v};
}
template <class T, class C, class E>
inline std::vector<std::pair<T, i64>> kp_rle(const C& a) {
    std::vector<std::pair<T, i64>> r;
    for (std::size_t i = 0; i < a.size(); i++) {
        if (i > 0 && E{}((T)a[i], (T)a[i - 1])) {
            r.back().second++;
        } else {
            r.push_back(std::pair<T, i64>{(T)a[i], 1});
        }
    }
    return r;
}
inline std::vector<std::string> kp_utf8_chars(const std::string& s) {
    std::vector<std::string> r;
    std::size_t i = 0;
    while (i < s.size()) {
        unsigned char c = (unsigned char)s[i];
        std::size_t n = c < 0x80 ? 1 : c < 0xE0 ? 2 : c < 0xF0 ? 3 : 4;
        if (i + n > s.size()) {
            n = s.size() - i;
        }
        r.push_back(s.substr(i, n));
        i += n;
    }
    return r;
}
struct kp_greater_char {
    bool operator()(char a, char b) const {
        return (unsigned char)a > (unsigned char)b;
    }
};
template <class C>
inline C kp_reversed(C a) {
    std::reverse(a.begin(), a.end());
    return a;
}
