// gen のプログラムだけ、kpc stress がコマンドライン引数で渡したシードを入れる（@seed より優先）。
inline i64 kp_seed_arg = -1;
inline std::mt19937_64& kp_rng() {
    static std::mt19937_64 r(kp_seed_arg >= 0 ? (u64)kp_seed_arg
                             : kp_seed >= 0   ? (u64)kp_seed
                                              : (u64)std::chrono::steady_clock::now().time_since_epoch().count());
    return r;
}
inline i64 kp_rand(i64 lo, i64 hi) {
    return std::uniform_int_distribution<i64>(lo, hi)(kp_rng());
}
template <class T>
inline void kp_shuffle(std::vector<T>& a) {
    std::shuffle(a.begin(), a.end(), kp_rng());
}
template <class T>
inline T kp_rand_choice(const std::vector<T>& a) {
    return a[(std::size_t)kp_rand(0, (i64)a.size() - 1)];
}
