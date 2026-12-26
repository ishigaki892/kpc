template <class T>
inline T kp_num(T x, kp_span sp) {
    if (std::isnan(x)) {
        kp_fail(sp, "X0019", "計算の結果が数になりません（NaN。0.0 / 0.0 や INF - INF など）");
    }
    return x;
}
