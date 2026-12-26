[[noreturn]] inline void kp_math_domain(const char* f, long double x, kp_span sp) {
    char b[64];
    std::snprintf(b, sizeof b, "%.15Lg", x);
    kp_fail(sp, "X0019", std::string(f) + " の引数が定義域の外です (" + b + ")");
}
template <class T> inline T kp_sqrt(T x, kp_span sp) {
    if (x < 0) {
        kp_math_domain("sqrt", x, sp);
    }
    return std::sqrt(x);
}
template <class T> inline T kp_log(T x, kp_span sp) {
    if (x <= 0) {
        kp_math_domain("log", x, sp);
    }
    return std::log(x);
}
template <class T> inline T kp_log2(T x, kp_span sp) {
    if (x <= 0) {
        kp_math_domain("log2", x, sp);
    }
    return std::log2(x);
}
template <class T> inline T kp_log10(T x, kp_span sp) {
    if (x <= 0) {
        kp_math_domain("log10", x, sp);
    }
    return std::log10(x);
}
template <class T> inline T kp_asin(T x, kp_span sp) {
    if (x < -1 || x > 1) {
        kp_math_domain("asin", x, sp);
    }
    return std::asin(x);
}
template <class T> inline T kp_acos(T x, kp_span sp) {
    if (x < -1 || x > 1) {
        kp_math_domain("acos", x, sp);
    }
    return std::acos(x);
}
template <class T> inline T kp_pow(T x, T y, kp_span sp) {
    if ((x < 0 && std::floor(y) != y) || (x == 0 && y < 0)) {
        char b[128];
        std::snprintf(b, sizeof b, "%.15Lg, %.15Lg", (long double)x, (long double)y);
        kp_fail(sp, "X0019", std::string("pow の引数が定義域の外です (") + b + ")");
    }
    return std::pow(x, y);
}
template <class T> inline T kp_sin(T x, kp_span sp) {
    if (std::isinf(x)) {
        kp_math_domain("sin", x, sp);
    }
    return std::sin(x);
}
template <class T> inline T kp_cos(T x, kp_span sp) {
    if (std::isinf(x)) {
        kp_math_domain("cos", x, sp);
    }
    return std::cos(x);
}
template <class T> inline T kp_tan(T x, kp_span sp) {
    if (std::isinf(x)) {
        kp_math_domain("tan", x, sp);
    }
    return std::tan(x);
}
