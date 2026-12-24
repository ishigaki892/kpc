constexpr i64 kp_INF_i64 = 2000000000000000000LL;
constexpr i128 kp_INF_i128 = (i128)2000000000000000000LL * (i128)1000000000000000000LL;
// INF に値を足し引きしても真のままになるよう、境目は INF の半分に置く（仕様書「INF」の表）
inline bool kp_is_inf_i64(i64 x) {
    return x >= kp_INF_i64 / 2 || x <= -(kp_INF_i64 / 2);
}
inline bool kp_is_inf_i128(i128 x) {
    return x >= kp_INF_i128 / 2 || x <= -(kp_INF_i128 / 2);
}
inline bool kp_is_inf_f64(double x) {
    return std::isinf(x);
}
inline bool kp_is_inf_f80(long double x) {
    return std::isinf(x);
}
