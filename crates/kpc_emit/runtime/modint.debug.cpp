template <class M>
inline const M& kp_minv_check(const M& b, kp_span sp) {
    if (std::gcd((i64)b.val(), (i64)M::mod()) != 1) {
        kp_fail(sp, "X0010", "modint の逆元がありません (値 " + std::to_string(b.val()) + ", 法 " + std::to_string(M::mod()) + ")");
    }
    return b;
}
template <class M>
inline M kp_mpow_c(M a, i64 b, kp_span sp) {
    if (b < 0) {
        kp_minv_check<M>(a, sp);
    }
    return kp_mpow<M>(a, b);
}
template <int K>
inline void kp_dmint_set_mod_c(i64 m, kp_span sp) {
    if (m < 1 || m > 2147483647) {
        kp_fail(sp, "X0011", "set_mod の法 " + std::to_string(m) + " が 1 以上 2^31-1 以下ではありません");
    }
    kp_dmint_set_mod<K>(m);
}
template <int K>
inline atcoder::dynamic_modint<K> kp_dmint_c(i64 x, kp_span sp) {
    if (!kp_dmint_state<K>::set) {
        kp_fail(sp, "X0011", "dmint の法を set_mod で設定する前に値を作っています");
    }
    return kp_dmint<K>(x);
}
inline void kp_mint_digits_check(const std::string& s, kp_span sp) {
    std::size_t i = (s[0] == '-' || s[0] == '+') ? 1 : 0;
    if (i == s.size()) {
        kp_fail(sp, "X0014", "入力 \"" + s + "\" は数ではありません");
    }
    for (; i < s.size(); i++) {
        if (s[i] < '0' || s[i] > '9') {
            kp_fail(sp, "X0014", "入力 \"" + s + "\" は数ではありません");
        }
    }
}
template <class M>
inline M kp_read_mint_c(kp_span sp) {
    std::string s = kp_in_token_c(sp, "mint");
    kp_mint_digits_check(s, sp);
    return kp_parse_mint<M>(s);
}
template <int K>
inline atcoder::dynamic_modint<K> kp_read_dmint_c(kp_span sp) {
    if (!kp_dmint_state<K>::set) {
        kp_fail(sp, "X0011", "dmint の法を set_mod で設定する前に値を読んでいます");
    }
    std::string s = kp_in_token_c(sp, "dmint");
    kp_mint_digits_check(s, sp);
    return kp_parse_mint<atcoder::dynamic_modint<K>>(s);
}
