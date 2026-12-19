// modint（C++出力 8.1）。ACL の static_modint / dynamic_modint を使う。
// 負の指数は逆元の累乗。b == INT_MIN でも溢れないよう、-(b + 1) + 1 を符号なしで作る。
template <class M>
inline M kp_mpow(M a, i64 b) {
    u64 n;
    if (b < 0) {
        a = a.inv();
        n = (u64)(-(b + 1)) + 1;
    } else {
        n = (u64)b;
    }
    M r = 1;
    while (n > 0) {
        if (n & 1) {
            r *= a;
        }
        a *= a;
        n >>= 1;
    }
    return r;
}
// dmint<K> の法を設定したか（値 0 は設定の前でも作れる。仕様書「最上位の文と変数の変換」）。
template <int K>
struct kp_dmint_state {
    static inline bool set = false;
};
template <int K>
inline void kp_dmint_set_mod(i64 m) {
    atcoder::dynamic_modint<K>::set_mod((int)m);
    kp_dmint_state<K>::set = true;
}
template <int K>
inline atcoder::dynamic_modint<K> kp_dmint(i64 x) {
    return atcoder::dynamic_modint<K>(x);
}
template <class M>
inline void kp_print_mint(const M& x) {
    kp_print_int((i64)x.val());
}
template <class M>
inline std::string kp_tostr_mint(const M& x) {
    return std::to_string(x.val());
}
// 数字を 1 桁ずつ法で割りながら読む（int に収まらない値も読める。C++出力 14 章の仮案 12）。
template <class M>
inline M kp_parse_mint(const std::string& s) {
    std::size_t i = 0;
    bool neg = false;
    if (i < s.size() && (s[i] == '-' || s[i] == '+')) {
        neg = s[i] == '-';
        i += 1;
    }
    M r = 0;
    for (; i < s.size(); i++) {
        r = r * 10 + (int)(s[i] - '0');
    }
    return neg ? -r : r;
}
template <class M>
inline M kp_read_mint() {
    return kp_parse_mint<M>(kp_in_token());
}
template <int K>
inline atcoder::dynamic_modint<K> kp_read_dmint() {
    return kp_parse_mint<atcoder::dynamic_modint<K>>(kp_in_token());
}
