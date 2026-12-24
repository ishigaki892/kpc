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
// 自作の `fn <` で並べるとき。等しいとみなす要素どうしの順を変えない。
template <class C, class L>
inline C kp_stable_sorted(C a) {
    std::stable_sort(a.begin(), a.end(), L{});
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
template <class T, class E>
inline i64 kp_vec_count(const std::vector<T>& a, const T& x) {
    i64 n = 0;
    for (const T& y : a) {
        if (E{}(y, x)) {
            n++;
        }
    }
    return n;
}
template <class T>
inline void kp_vec_insert(std::vector<T>& a, i64 i, const T& x) {
    a.insert(a.begin() + i, x);
}
template <class T>
inline T kp_vec_remove_at(std::vector<T>& a, i64 i) {
    T x = std::move(a[i]);
    a.erase(a.begin() + i);
    return x;
}
template <class T, class E>
inline i64 kp_vec_index_or(const std::vector<T>& a, const T& x, i64 d) {
    for (std::size_t i = 0; i < a.size(); i++) {
        if (E{}(a[i], x)) {
            return (i64)i;
        }
    }
    return d;
}
template <class T, class E>
inline i64 kp_vec_index(const std::vector<T>& a, const T& x) {
    return kp_vec_index_or<T, E>(a, x, -1);
}
template <class T>
inline void kp_vec_extend(std::vector<T>& a, const std::vector<T>& b) {
    std::size_t n = b.size();
    if (a.capacity() < a.size() + n) {
        a.reserve(std::max(a.size() + n, a.size() * 2));
    }
    for (std::size_t i = 0; i < n; i++) {
        a.push_back(b[i]);
    }
}
template <class T>
inline std::vector<T> kp_vec_concat(std::vector<T> a, const std::vector<T>& b) {
    a.insert(a.end(), b.begin(), b.end());
    return a;
}
template <class T, class K, class F, class L>
inline T kp_max_by_key(const std::vector<T>& a, const F& f) {
    std::size_t j = 0;
    K best = f(a[0]);
    for (std::size_t i = 1; i < a.size(); i++) {
        K k = f(a[i]);
        if (L{}(best, k)) {
            best = std::move(k);
            j = i;
        }
    }
    return a[j];
}
template <class T, class K, class F, class L>
inline T kp_min_by_key(const std::vector<T>& a, const F& f) {
    std::size_t j = 0;
    K best = f(a[0]);
    for (std::size_t i = 1; i < a.size(); i++) {
        K k = f(a[i]);
        if (L{}(k, best)) {
            best = std::move(k);
            j = i;
        }
    }
    return a[j];
}
template <class T, class F>
inline T kp_find(const std::vector<T>& a, const F& f) {
    for (const T& x : a) {
        if (f(x)) {
            return x;
        }
    }
    return a[0];
}
template <class T, class F>
inline T kp_find_or(const std::vector<T>& a, const F& f, const T& d) {
    for (const T& x : a) {
        if (f(x)) {
            return x;
        }
    }
    return d;
}
template <class T, class J, class F>
inline J kp_fold(const std::vector<T>& a, J r, const F& f) {
    for (const T& x : a) {
        r = f(r, x);
    }
    return r;
}
inline i64 kp_mex(const std::vector<i64>& a) {
    std::vector<char> seen(a.size() + 1);
    for (i64 x : a) {
        if (0 <= x && x < (i64)seen.size()) {
            seen[x] = 1;
        }
    }
    i64 r = 0;
    while (seen[r]) {
        r++;
    }
    return r;
}
template <class R>
inline std::vector<R> kp_transpose(const std::vector<R>& g) {
    std::vector<R> r(g.empty() ? 0 : g[0].size());
    for (std::size_t j = 0; j < r.size(); j++) {
        r[j].resize(g.size());
        for (std::size_t i = 0; i < g.size(); i++) {
            r[j][i] = g[i][j];
        }
    }
    return r;
}
template <class R>
inline std::vector<R> kp_rotate_cw(const std::vector<R>& g) {
    std::vector<R> r = kp_transpose<R>(g);
    for (R& row : r) {
        std::reverse(row.begin(), row.end());
    }
    return r;
}
template <class R>
inline std::vector<R> kp_rotate_ccw(const std::vector<R>& g) {
    std::vector<R> r = kp_transpose<R>(g);
    std::reverse(r.begin(), r.end());
    return r;
}
template <class T>
inline std::vector<std::vector<T>> kp_prefix2d(const std::vector<std::vector<T>>& g) {
    std::size_t w = g.empty() ? 0 : g[0].size();
    std::vector<std::vector<T>> r(g.size() + 1, std::vector<T>(w + 1));
    for (std::size_t i = 0; i < g.size(); i++) {
        T s = 0;
        for (std::size_t j = 0; j < w; j++) {
            s += g[i][j];
            r[i + 1][j + 1] = r[i][j + 1] + s;
        }
    }
    return r;
}
template <class T, class L>
inline bool kp_next_permutation(std::vector<T>& a) {
    return std::next_permutation(a.begin(), a.end(), L{});
}
template <class T, class L>
inline i64 kp_argmax(const std::vector<T>& a) {
    std::size_t k = 0;
    for (std::size_t i = 1; i < a.size(); i++) {
        if (L{}(a[k], a[i])) {
            k = i;
        }
    }
    return (i64)k;
}
template <class T, class L>
inline i64 kp_argmin(const std::vector<T>& a) {
    std::size_t k = 0;
    for (std::size_t i = 1; i < a.size(); i++) {
        if (L{}(a[i], a[k])) {
            k = i;
        }
    }
    return (i64)k;
}
inline std::vector<i64> kp_digits(i64 n, i64 b) {
    std::vector<i64> r;
    do {
        r.push_back(n % b);
        n /= b;
    } while (n > 0);
    std::reverse(r.begin(), r.end());
    return r;
}
inline i64 kp_from_digits(const std::vector<i64>& a, i64 b) {
    i64 r = 0;
    for (i64 x : a) {
        r = r * b + x;
    }
    return r;
}
template <class T, class L>
inline std::vector<i64> kp_lis(const std::vector<T>& a, bool strict) {
    std::vector<i64> t;
    std::vector<i64> p(a.size(), -1);
    for (i64 i = 0; i < (i64)a.size(); i++) {
        std::size_t lo = 0;
        std::size_t hi = t.size();
        while (lo < hi) {
            std::size_t m = (lo + hi) / 2;
            if (strict ? L{}(a[t[m]], a[i]) : !L{}(a[i], a[t[m]])) {
                lo = m + 1;
            } else {
                hi = m;
            }
        }
        if (lo > 0) {
            p[i] = t[lo - 1];
        }
        if (lo == t.size()) {
            t.push_back(i);
        } else {
            t[lo] = i;
        }
    }
    std::vector<i64> r(t.size());
    i64 k = t.empty() ? -1 : t.back();
    for (std::size_t j = t.size(); j-- > 0;) {
        r[j] = k;
        k = p[k];
    }
    return r;
}
