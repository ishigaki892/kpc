template <class M>
struct kp_mod_ready {
    static bool get() {
        return true;
    }
};
template <int K>
struct kp_mod_ready<atcoder::dynamic_modint<K>> {
    static bool get() {
        return kp_dmint_state<K>::set;
    }
};
template <class M>
inline void kp_comb_check(i64 n, const char* what, kp_span sp) {
    static i64 checked = 0;
    if (!kp_mod_ready<M>::get()) {
        kp_fail(sp, "X0011", "dmint の法を set_mod で設定する前に " + std::string(what) + " を呼んでいます");
    }
    i64 m = (i64)M::mod();
    if (checked != m) {
        bool prime = m >= 2;
        for (i64 p = 2; p * p <= m && prime; p++) {
            prime = m % p != 0;
        }
        if (!prime) {
            kp_fail(sp, "X0011", std::string(what) + " の法は素数でなければなりません (法 " + std::to_string(m) + ")");
        }
        checked = m;
    }
    if (n >= m) {
        kp_fail(sp, "X0011", std::string(what) + " の第 1 引数 " + std::to_string(n) + " が法 " + std::to_string(m) + " 以上です");
    }
}
template <class M>
inline M kp_comb_c(i64 n, i64 r, kp_span sp) {
    kp_comb_check<M>(n, "comb", sp);
    return kp_comb<M>(n, r);
}
template <class M>
inline M kp_perm_c(i64 n, i64 r, kp_span sp) {
    kp_comb_check<M>(n, "perm", sp);
    return kp_perm<M>(n, r);
}
