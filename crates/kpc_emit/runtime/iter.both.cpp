// 列挙のループ（combinations・permutations・subsets）。next() が真の間、cur が今の要素。
template <class T, class C>
inline std::vector<T> kp_items(const C& c) {
    std::vector<T> r;
    r.reserve(c.size());
    for (const typename C::value_type& x : c) {
        r.push_back(T(x));
    }
    return r;
}
inline std::vector<i64> kp_range_items(const kp_range& r) {
    std::vector<i64> v;
    v.reserve((std::size_t)r.count);
    for (i64 i = 0; i < (i64)r.count; i++) {
        v.push_back(kp_range_at(r, i));
    }
    return v;
}
template <class T>
struct kp_combinations {
    std::vector<T> a;
    std::vector<T> cur;
    std::vector<i64> c;
    i64 k;
    bool started = false;
    kp_combinations(const std::vector<T>& a_, i64 k_) : a(a_), k(k_) {}
    bool next() {
        i64 n = (i64)a.size();
        i64 i = 0;
        if (!started) {
            started = true;
            if (k < 0 || k > n) {
                return false;
            }
            c.resize(k);
            cur.resize(k);
        } else {
            i = k - 1;
            while (i >= 0 && c[i] == n - k + i) {
                i--;
            }
            if (i < 0) {
                return false;
            }
            c[i]++;
            cur[i] = a[c[i]];
            i++;
        }
        for (; i < k; i++) {
            c[i] = i == 0 ? 0 : c[i - 1] + 1;
            cur[i] = a[c[i]];
        }
        return true;
    }
};
template <class T>
struct kp_permutations {
    std::vector<T> a;
    std::vector<T> cur;
    std::vector<i64> p;
    bool started = false;
    explicit kp_permutations(const std::vector<T>& a_) : a(a_) {}
    bool next() {
        if (!started) {
            started = true;
            cur = a;
            p.resize(a.size());
            std::iota(p.begin(), p.end(), (i64)0);
            return true;
        }
        if (!std::next_permutation(p.begin(), p.end())) {
            return false;
        }
        for (std::size_t i = 0; i < p.size(); i++) {
            cur[i] = a[p[i]];
        }
        return true;
    }
};
struct kp_subsets {
    std::vector<i64> cur;
    i64 n;
    u64 s = 0;
    bool started = false;
    explicit kp_subsets(i64 n_) : n(n_) {}
    bool next() {
        if (started) {
            s++;
        }
        started = true;
        if (n < 0 || n > 62 || s >> n != 0) {
            return false;
        }
        cur.clear();
        for (i64 i = 0; i < n; i++) {
            if (s >> i & 1) {
                cur.push_back(i);
            }
        }
        return true;
    }
};
template <class T>
inline kp_combinations<T> kp_make_combinations(const std::vector<T>& a, i64 k) {
    return kp_combinations<T>(a, k);
}
template <class T>
inline kp_permutations<T> kp_make_permutations(const std::vector<T>& a) {
    return kp_permutations<T>(a);
}
inline kp_subsets kp_make_subsets(i64 n) {
    return kp_subsets(n);
}
inline i64 kp_windows_count(i64 n, i64 k) {
    return k < 1 || k > n ? 0 : n - k + 1;
}
