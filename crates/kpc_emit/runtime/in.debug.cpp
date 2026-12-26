inline std::string kp_in_token_c(kp_span sp, const char* what) {
    std::string s = kp_in_token();
    if (s.empty()) {
        kp_fail(sp, "X0014", std::string("入力が終わっています（") + what + " を読もうとしました）");
    }
    return s;
}
inline u128 kp_in_parse_uint_c(const std::string& s, std::size_t i, u128 limit, kp_span sp, const char* what) {
    if (i == s.size()) {
        kp_fail(sp, "X0014", "整数ではない入力です: \"" + s + "\"");
    }
    u128 v = 0;
    for (; i < s.size(); i++) {
        if (s[i] < '0' || s[i] > '9') {
            kp_fail(sp, "X0014", "整数ではない入力です: \"" + s + "\"");
        }
        u128 d = (u128)(s[i] - '0');
        if (v > (limit - d) / 10) {
            kp_fail(sp, "X0014", "入力の整数 " + s + " が " + what + " に収まりません");
        }
        v = v * 10 + d;
    }
    return v;
}
inline i64 kp_read_int_c(kp_span sp) {
    std::string s = kp_in_token_c(sp, "int");
    std::size_t i = 0;
    bool neg = false;
    if (s[0] == '-' || s[0] == '+') {
        neg = s[0] == '-';
        i = 1;
    }
    u128 limit = neg ? (u128)9223372036854775808ULL : (u128)9223372036854775807ULL;
    u64 v = (u64)kp_in_parse_uint_c(s, i, limit, sp, "int");
    return neg ? (i64)(0ULL - v) : (i64)v;
}
inline i64 kp_read_int1_c(kp_span sp) {
    i64 v = kp_read_int_c(sp);
    if (v == 0) {
        kp_warn(sp, "X1001", "int1 の入力が 0 です（-1 になります）");
    }
    if (v == kp_INT_MIN) {
        kp_fail(sp, "X0014", "int1 の入力から 1 を引くと int に収まりません");
    }
    return v - 1;
}
inline i128 kp_read_i128_c(kp_span sp) {
    std::string s = kp_in_token_c(sp, "i128");
    std::size_t i = 0;
    bool neg = false;
    if (s[0] == '-' || s[0] == '+') {
        neg = s[0] == '-';
        i = 1;
    }
    u128 max = ((u128)1 << 127) - 1;
    u128 limit = neg ? max + 1 : max;
    u128 v = kp_in_parse_uint_c(s, i, limit, sp, "i128");
    return neg ? (i128)((u128)0 - v) : (i128)v;
}
inline double kp_read_float_c(kp_span sp) {
    std::string s = kp_in_token_c(sp, "float");
    char* end = nullptr;
    double v = std::strtod(s.c_str(), &end);
    if (end != s.c_str() + s.size() || std::isnan(v)) {
        kp_fail(sp, "X0014", "数ではない入力です: \"" + s + "\"");
    }
    return v;
}
inline long double kp_read_f80_c(kp_span sp) {
    std::string s = kp_in_token_c(sp, "f80");
    char* end = nullptr;
    long double v = std::strtold(s.c_str(), &end);
    if (end != s.c_str() + s.size() || std::isnan(v)) {
        kp_fail(sp, "X0014", "数ではない入力です: \"" + s + "\"");
    }
    return v;
}
inline std::string kp_read_str_c(kp_span sp) {
    return kp_in_token_c(sp, "str");
}
inline char kp_read_char_c(kp_span sp) {
    while (kp_in_peek() != EOF && kp_in_space(kp_in_peek())) {
        kp_in_get();
    }
    if (kp_in_peek() == EOF) {
        kp_fail(sp, "X0014", "入力が終わっています（char を読もうとしました）");
    }
    kp_in_after_word = true;
    return (char)kp_in_get();
}
inline std::string kp_read_line_c(kp_span sp) {
    std::string s;
    if (!kp_read_line_into(s)) {
        kp_fail(sp, "X0014", "入力が終わっています（line を読もうとしました）");
    }
    return s;
}
