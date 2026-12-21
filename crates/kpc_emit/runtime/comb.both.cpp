// 階乗とその逆元の表。足りなくなったら伸ばす。dmint の法が変わったら作り直す。法は素数とする。
template <class M>
struct kp_fact {
    static inline std::vector<M> f;
    static inline std::vector<M> inv;
    static inline i64 mod = 0;
    static void grow(i64 n) {
        if (mod != (i64)M::mod()) {
            mod = (i64)M::mod();
            f.clear();
            inv.clear();
        }
        i64 k = (i64)f.size();
        if (n < k) {
            return;
        }
        i64 m = std::min(std::max(n + 1, 2 * k), mod);
        f.resize(m);
        inv.resize(m);
        if (k == 0) {
            f[0] = 1;
            k = 1;
        }
        for (i64 i = k; i < m; i++) {
            f[i] = f[i - 1] * M(i);
        }
        inv[m - 1] = f[m - 1].inv();
        for (i64 i = m - 1; i >= k; i--) {
            inv[i - 1] = inv[i] * M(i);
        }
    }
};
template <class M>
inline M kp_comb(i64 n, i64 r) {
    if (r < 0 || r > n) {
        return M(0);
    }
    kp_fact<M>::grow(n);
    return kp_fact<M>::f[n] * kp_fact<M>::inv[r] * kp_fact<M>::inv[n - r];
}
template <class M>
inline M kp_perm(i64 n, i64 r) {
    if (r < 0 || r > n) {
        return M(0);
    }
    kp_fact<M>::grow(n);
    return kp_fact<M>::f[n] * kp_fact<M>::inv[n - r];
}
