inline void kp_str_check_pat(const std::string& t, const char* what, kp_span sp) {
    if (t.empty()) {
        kp_fail(sp, "X0019", std::string(what) + " に空の文字列は渡せません");
    }
}
inline i64 kp_str_count_c(const std::string& s, const std::string& t, kp_span sp) {
    kp_str_check_pat(t, "count", sp);
    return kp_str_count(s, t);
}
inline std::string kp_str_replace_c(const std::string& s, const std::string& a, const std::string& b, kp_span sp) {
    kp_str_check_pat(a, "replace の第 1 引数", sp);
    return kp_str_replace(s, a, b);
}
inline std::vector<std::string> kp_str_split_c(const std::string& s, const std::string& t, kp_span sp) {
    kp_str_check_pat(t, "split", sp);
    return kp_str_split(s, t);
}
inline i64 kp_str_index_or_c(const std::string& s, const std::string& t, i64 d, kp_span sp) {
    kp_str_check_pat(t, "index", sp);
    return kp_str_index_or(s, t, d);
}
inline i64 kp_str_index_c(const std::string& s, const std::string& t, kp_span sp) {
    kp_str_check_pat(t, "index", sp);
    i64 i = kp_str_index(s, t);
    if (i < 0) {
        kp_fail(sp, "X0009", "index で探した文字列 \"" + t + "\" がありません");
    }
    return i;
}
template <class T>
inline T kp_str_to_int_c(const std::string& s, kp_span sp) {
    std::size_t i = !s.empty() && (s[0] == '-' || s[0] == '+') ? 1 : 0;
    bool neg = i == 1 && s[0] == '-';
    if (i == s.size()) {
        kp_fail(sp, "X0019", "数字の無い文字列 \"" + s + "\" は整数にできません");
    }
    T r = 0;
    for (; i < s.size(); i++) {
        if (s[i] < '0' || s[i] > '9') {
            kp_fail(sp, "X0019", "数字でない文字のある文字列 \"" + s + "\" は整数にできません");
        }
        T d = (T)(s[i] - '0');
        if (__builtin_mul_overflow(r, (T)10, &r) || __builtin_add_overflow(r, neg ? -d : d, &r)) {
            kp_fail(sp, "X0007", "\"" + s + "\" は" + (sizeof(T) == 8 ? " int " : " i128 ") + "に収まりません");
        }
    }
    return r;
}
