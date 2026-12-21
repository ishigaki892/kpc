inline u64 kp_mulmod_u64(u64 a, u64 b, u64 m) {
    return (u64)((u128)a * b % m);
}
inline u64 kp_powmod_u64(u64 a, u64 n, u64 m) {
    u64 r = 1 % m;
    a %= m;
    while (n > 0) {
        if (n & 1) {
            r = kp_mulmod_u64(r, a, m);
        }
        a = kp_mulmod_u64(a, a, m);
        n >>= 1;
    }
    return r;
}
// ミラー・ラビン。最初の 12 個の素数を底にすると 2^64 未満のすべての整数で正しい。
inline bool kp_is_prime(i64 x) {
    if (x < 2) {
        return false;
    }
    u64 n = (u64)x;
    const u64 bases[12] = {2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37};
    for (u64 p : bases) {
        if (n % p == 0) {
            return n == p;
        }
    }
    int s = __builtin_ctzll(n - 1);
    u64 d = (n - 1) >> s;
    for (u64 p : bases) {
        u64 y = kp_powmod_u64(p, d, n);
        if (y == 1 || y == n - 1) {
            continue;
        }
        bool composite = true;
        for (int i = 1; i < s && composite; i++) {
            y = kp_mulmod_u64(y, y, n);
            composite = y != n - 1;
        }
        if (composite) {
            return false;
        }
    }
    return true;
}
// ポラード・ロー法（ブレントの改良）。n は奇数の合成数。自明でない約数を返す。
inline u64 kp_pollard(u64 n) {
    for (u64 c = 1;; c++) {
        u64 x = 0;
        u64 y = 2;
        u64 ys = 2;
        u64 q = 1;
        u64 g = 1;
        for (i64 r = 1; g == 1; r *= 2) {
            x = y;
            for (i64 i = 0; i < r; i++) {
                y = (u64)(((u128)y * y + c) % n);
            }
            for (i64 k = 0; k < r && g == 1; k += 128) {
                ys = y;
                for (i64 i = 0; i < 128 && i < r - k; i++) {
                    y = (u64)(((u128)y * y + c) % n);
                    q = kp_mulmod_u64(q, x > y ? x - y : y - x, n);
                }
                g = std::gcd(q, n);
            }
        }
        if (g == n) {
            g = 1;
            while (g == 1) {
                ys = (u64)(((u128)ys * ys + c) % n);
                g = std::gcd(x > ys ? x - ys : ys - x, n);
            }
        }
        if (g != n) {
            return g;
        }
    }
}
inline void kp_factor_push(u64 n, std::vector<i64>& r) {
    if (n == 1) {
        return;
    }
    if (kp_is_prime((i64)n)) {
        r.push_back((i64)n);
        return;
    }
    u64 d = kp_pollard(n);
    kp_factor_push(d, r);
    kp_factor_push(n / d, r);
}
inline std::vector<std::pair<i64, i64>> kp_factorize(i64 x) {
    std::vector<i64> ps;
    u64 n = x > 0 ? (u64)x : 1;
    for (u64 p = 2; p < 100 && p * p <= n; p++) {
        while (n % p == 0) {
            ps.push_back((i64)p);
            n /= p;
        }
    }
    kp_factor_push(n, ps);
    std::sort(ps.begin(), ps.end());
    std::vector<std::pair<i64, i64>> r;
    for (i64 p : ps) {
        if (!r.empty() && r.back().first == p) {
            r.back().second++;
        } else {
            r.push_back(std::pair<i64, i64>{p, 1});
        }
    }
    return r;
}
inline std::vector<i64> kp_divisors(i64 x) {
    std::vector<i64> r;
    if (x <= 0) {
        return r;
    }
    r.push_back(1);
    for (const std::pair<i64, i64>& pe : kp_factorize(x)) {
        std::size_t k = r.size() * (std::size_t)pe.second;
        for (std::size_t i = 0; i < k; i++) {
            r.push_back(r[r.size() - k / (std::size_t)pe.second] * pe.first);
        }
    }
    std::sort(r.begin(), r.end());
    return r;
}
inline std::vector<i64> kp_primes(i64 n) {
    std::vector<i64> r;
    if (n < 2) {
        return r;
    }
    r.push_back(2);
    // 奇数だけの篩：i 番目が 2 * i + 1
    std::size_t m = (std::size_t)((n + 1) / 2);
    std::vector<char> comp(m);
    for (std::size_t i = 1; i < m; i++) {
        if (comp[i]) {
            continue;
        }
        std::size_t p = 2 * i + 1;
        r.push_back((i64)p);
        for (std::size_t j = p * p / 2; j < m; j += p) {
            comp[j] = 1;
        }
    }
    return r;
}
