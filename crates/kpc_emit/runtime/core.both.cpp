constexpr i64 kp_INT_MIN = std::numeric_limits<i64>::min();
constexpr i64 kp_INT_MAX = std::numeric_limits<i64>::max();
constexpr i128 kp_i128(u64 hi, u64 lo) {
    return (i128)(((u128)hi << 64) | (u128)lo);
}
constexpr i128 kp_I128_MIN = kp_i128(0x8000000000000000ULL, 0x0ULL);
constexpr i128 kp_I128_MAX = kp_i128(0x7fffffffffffffffULL, 0xffffffffffffffffULL);
