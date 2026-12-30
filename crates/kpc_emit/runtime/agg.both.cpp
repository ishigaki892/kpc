template <class T>
inline void kp_agg_sum(T& s, const T& x) {
    s += x;
}
// 同じ大きさなら先に見た方を残す（配列に入れて max / min を呼んだときと同じ）
template <class T, class L>
inline void kp_agg_max(T& s, bool& seen, T x) {
    if (!seen || L{}(s, x)) {
        s = std::move(x);
        seen = true;
    }
}
template <class T, class L>
inline void kp_agg_min(T& s, bool& seen, T x) {
    if (!seen || L{}(x, s)) {
        s = std::move(x);
        seen = true;
    }
}
template <class T>
inline const T& kp_agg_got(const T& s, bool, bool) {
    return s;
}
