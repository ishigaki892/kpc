inline void kp_out_char(char c) {
    std::cout.put(c);
}
inline void kp_out_str(const std::string& s) {
    std::cout.write(s.data(), (std::streamsize)s.size());
}
inline std::string kp_tostr_i128(i128 x) {
    if (x == 0) {
        return "0";
    }
    bool neg = x < 0;
    u128 u = neg ? (u128)0 - (u128)x : (u128)x;
    std::string s;
    while (u > 0) {
        s.push_back((char)('0' + (int)(u % 10)));
        u /= 10;
    }
    if (neg) {
        s.push_back('-');
    }
    std::reverse(s.begin(), s.end());
    return s;
}
inline void kp_print_int(i64 x) {
    std::cout << x;
}
inline void kp_print_i128(i128 x) {
    kp_out_str(kp_tostr_i128(x));
}
inline void kp_print_float(double x) {
    std::cout << x;
}
inline void kp_print_f80(long double x) {
    std::cout << x;
}
inline void kp_print_bool(bool x) {
    kp_out_str(x ? "true" : "false");
}
inline void kp_print_char(char c) {
    std::cout.put(c);
}
inline void kp_print_str(const std::string& s) {
    kp_out_str(s);
}
inline std::string kp_tostr_int(i64 x) {
    return std::to_string(x);
}
inline std::string kp_tostr_float(double x) {
    std::ostringstream o;
    o << std::fixed << std::setprecision(kp_prec) << x;
    return o.str();
}
inline std::string kp_tostr_f80(long double x) {
    std::ostringstream o;
    o << std::fixed << std::setprecision(kp_prec) << x;
    return o.str();
}
inline std::string kp_tostr_bool(bool x) {
    return x ? "true" : "false";
}
inline std::string kp_tostr_char(char c) {
    return std::string(1, c);
}
inline std::string kp_tostr_str(const std::string& s) {
    return s;
}
