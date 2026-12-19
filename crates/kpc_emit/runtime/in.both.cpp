inline int kp_in_peeked = -2;
inline bool kp_in_after_word = false;
inline int kp_in_peek() {
    if (kp_in_peeked == -2) {
        kp_in_peeked = getchar_unlocked();
    }
    return kp_in_peeked;
}
inline int kp_in_get() {
    int c = kp_in_peek();
    kp_in_peeked = -2;
    return c;
}
inline bool kp_in_space(int c) {
    return c == ' ' || c == '\n' || c == '\t' || c == '\r' || c == '\f' || c == '\v';
}
inline std::string kp_in_token() {
    while (kp_in_peek() != EOF && kp_in_space(kp_in_peek())) {
        kp_in_get();
    }
    std::string s;
    while (kp_in_peek() != EOF && !kp_in_space(kp_in_peek())) {
        s.push_back((char)kp_in_get());
    }
    kp_in_after_word = true;
    return s;
}
inline i64 kp_read_int() {
    std::string s = kp_in_token();
    std::size_t i = 0;
    bool neg = false;
    if (i < s.size() && (s[i] == '-' || s[i] == '+')) {
        neg = s[i] == '-';
        i += 1;
    }
    u64 v = 0;
    for (; i < s.size(); i++) {
        v = v * 10 + (u64)(s[i] - '0');
    }
    return neg ? (i64)(0ULL - v) : (i64)v;
}
inline i64 kp_read_int1() {
    return kp_read_int() - 1;
}
inline i128 kp_read_i128() {
    std::string s = kp_in_token();
    std::size_t i = 0;
    bool neg = false;
    if (i < s.size() && (s[i] == '-' || s[i] == '+')) {
        neg = s[i] == '-';
        i += 1;
    }
    u128 v = 0;
    for (; i < s.size(); i++) {
        v = v * 10 + (u128)(s[i] - '0');
    }
    return neg ? (i128)((u128)0 - v) : (i128)v;
}
inline double kp_read_float() {
    std::string s = kp_in_token();
    return std::strtod(s.c_str(), nullptr);
}
inline long double kp_read_f80() {
    std::string s = kp_in_token();
    return std::strtold(s.c_str(), nullptr);
}
inline std::string kp_read_str() {
    return kp_in_token();
}
inline char kp_read_char() {
    while (kp_in_peek() != EOF && kp_in_space(kp_in_peek())) {
        kp_in_get();
    }
    kp_in_after_word = true;
    return (char)kp_in_get();
}
inline bool kp_read_line_into(std::string& s) {
    std::string pending;
    if (kp_in_after_word) {
        while (kp_in_peek() == ' ' || kp_in_peek() == '\t' || kp_in_peek() == '\r') {
            pending.push_back((char)kp_in_get());
        }
        if (kp_in_peek() == '\n') {
            kp_in_get();
            pending.clear();
        }
    }
    kp_in_after_word = false;
    if (pending.empty() && kp_in_peek() == EOF) {
        s.clear();
        return false;
    }
    s = pending;
    while (kp_in_peek() != EOF && kp_in_peek() != '\n') {
        s.push_back((char)kp_in_get());
    }
    if (kp_in_peek() == '\n') {
        kp_in_get();
    }
    while (!s.empty() && s.back() == '\r') {
        s.pop_back();
    }
    return true;
}
inline std::string kp_read_line() {
    std::string s;
    kp_read_line_into(s);
    return s;
}
inline bool kp_in_has_token() {
    while (kp_in_peek() != EOF && kp_in_space(kp_in_peek())) {
        kp_in_get();
    }
    return kp_in_peek() != EOF;
}
inline bool kp_in_has_line() {
    return kp_in_peek() != EOF;
}
