// mod 2^61 - 1 のローリングハッシュ。基数は 1 回の実行で共通
constexpr u64 kp_rh_mod = (1ULL << 61) - 1;
inline u64 kp_rh_mul(u64 a, u64 b) {
    unsigned __int128 t = (unsigned __int128)a * b;
    u64 r = (u64)(t & kp_rh_mod) + (u64)(t >> 61);
    return r >= kp_rh_mod ? r - kp_rh_mod : r;
}
inline u64 kp_rh_base() {
    static const u64 b = kp_splitmix64(kp_seed >= 0 ? (u64)kp_seed : kp_hash_seed) % (kp_rh_mod - 1000) + 500;
    return b;
}
inline const std::vector<u64>& kp_rh_pow(std::size_t n) {
    static std::vector<u64> p(1, 1);
    while (p.size() <= n) {
        p.push_back(kp_rh_mul(p.back(), kp_rh_base()));
    }
    return p;
}
struct kp_rolling_hash {
    std::vector<u64> h = std::vector<u64>(1, 0);
    void push(u64 x) {
        u64 v = kp_rh_mul(h.back(), kp_rh_base()) + x;
        h.push_back(v >= kp_rh_mod ? v - kp_rh_mod : v);
    }
    i64 size() const {
        return (i64)h.size() - 1;
    }
};
inline kp_rolling_hash kp_rh_of_str(const std::string& s) {
    kp_rolling_hash r;
    r.h.reserve(s.size() + 1);
    for (char c : s) {
        r.push((u64)(unsigned char)c + 1);
    }
    kp_rh_pow(s.size());
    return r;
}
inline kp_rolling_hash kp_rh_of_vec(const std::vector<i64>& a) {
    kp_rolling_hash r;
    r.h.reserve(a.size() + 1);
    for (i64 x : a) {
        r.push(kp_splitmix64((u64)x) % (kp_rh_mod - 1) + 1);
    }
    kp_rh_pow(a.size());
    return r;
}
inline i64 kp_rh_get(const kp_rolling_hash& h, i64 l, i64 r) {
    if (l >= r) {
        return 0;
    }
    u64 v = h.h[r] + kp_rh_mod - kp_rh_mul(h.h[l], kp_rh_pow(r - l)[r - l]);
    return (i64)(v >= kp_rh_mod ? v - kp_rh_mod : v);
}
inline i64 kp_rh_lcp(const kp_rolling_hash& h, i64 i, i64 j) {
    i64 lo = 0;
    i64 hi = h.size() - std::max(i, j) + 1;
    while (hi - lo > 1) {
        i64 k = (lo + hi) / 2;
        if (kp_rh_get(h, i, i + k) == kp_rh_get(h, j, j + k)) {
            lo = k;
        } else {
            hi = k;
        }
    }
    return lo;
}
