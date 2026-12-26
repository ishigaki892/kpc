template <class T, class C>
inline T kp_max_vec_c(const C& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空のコレクションの max です");
    }
    return kp_max_vec<T, C>(a);
}
template <class T, class C>
inline T kp_min_vec_c(const C& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空のコレクションの min です");
    }
    return kp_min_vec<T, C>(a);
}
template <class T, class C, class L>
inline T kp_max_by_c(const C& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空のコレクションの max です");
    }
    return kp_max_by<T, C, L>(a);
}
template <class T, class C, class L>
inline T kp_min_by_c(const C& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空のコレクションの min です");
    }
    return kp_min_by<T, C, L>(a);
}
template <class T, class C>
inline T kp_sum_coll_c(const C& a, kp_span sp) {
    T s = 0;
    for (const T& x : a) {
        if constexpr (std::is_same_v<T, i64> || std::is_same_v<T, i128>) {
            if (__builtin_add_overflow(s, x, &s)) {
                kp_fail(sp, "X0003", "整数のオーバーフローです (sum)");
            }
        } else {
            s += x;
        }
        if constexpr (std::is_floating_point_v<T>) {
            if (std::isnan(s)) {
                kp_fail(sp, "X0019", "sum の結果が数になりません（NaN）");
            }
        }
    }
    return s;
}
template <class T>
inline void kp_vec_insert_c(std::vector<T>& a, i64 i, const T& x, kp_span sp) {
    if (i < 0 || i > (i64)a.size()) {
        kp_fail(sp, "X0001", "挿入の位置 " + std::to_string(i) + " が範囲外です (len = " + std::to_string(a.size()) + ")");
    }
    kp_vec_insert<T>(a, i, x);
}
template <class T>
inline T kp_vec_remove_at_c(std::vector<T>& a, i64 i, kp_span sp) {
    if (i < 0 || i >= (i64)a.size()) {
        kp_fail(sp, "X0001", "添字 " + std::to_string(i) + " が範囲外です (len = " + std::to_string(a.size()) + ")");
    }
    return kp_vec_remove_at<T>(a, i);
}
template <class T, class E>
inline i64 kp_vec_index_c(const std::vector<T>& a, const T& x, kp_span sp) {
    i64 i = kp_vec_index_or<T, E>(a, x, -1);
    if (i < 0) {
        kp_fail(sp, "X0009", "index で探した値が配列にありません (len = " + std::to_string(a.size()) + ")");
    }
    return i;
}
template <class T, class L>
inline i64 kp_argmax_c(const std::vector<T>& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空の配列の argmax です");
    }
    return kp_argmax<T, L>(a);
}
template <class T, class L>
inline i64 kp_argmin_c(const std::vector<T>& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空の配列の argmin です");
    }
    return kp_argmin<T, L>(a);
}
inline std::vector<i64> kp_digits_c(i64 n, i64 b, kp_span sp) {
    if (b < 2) {
        kp_fail(sp, "X0019", "digits の基数が 2 より小さいです (" + std::to_string(b) + ")");
    }
    if (n < 0) {
        kp_fail(sp, "X0019", "digits の引数が負です (" + std::to_string(n) + ")");
    }
    return kp_digits(n, b);
}
inline i64 kp_from_digits_c(const std::vector<i64>& a, i64 b, kp_span sp) {
    if (b < 2) {
        kp_fail(sp, "X0019", "from_digits の基数が 2 より小さいです (" + std::to_string(b) + ")");
    }
    i64 r = 0;
    for (i64 x : a) {
        if (x < 0 || x >= b) {
            kp_fail(sp, "X0019", "from_digits の桁 " + std::to_string(x) + " が範囲外です (基数 " + std::to_string(b) + ")");
        }
        if (__builtin_mul_overflow(r, b, &r) || __builtin_add_overflow(r, x, &r)) {
            kp_fail(sp, "X0003", "int のオーバーフローです (from_digits)");
        }
    }
    return r;
}
template <class T, class K, class F, class L>
inline T kp_max_by_key_c(const std::vector<T>& a, const F& f, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空の配列の max_by_key です");
    }
    return kp_max_by_key<T, K, F, L>(a, f);
}
template <class T, class K, class F, class L>
inline T kp_min_by_key_c(const std::vector<T>& a, const F& f, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空の配列の min_by_key です");
    }
    return kp_min_by_key<T, K, F, L>(a, f);
}
template <class T, class F>
inline T kp_find_c(const std::vector<T>& a, const F& f, kp_span sp) {
    for (const T& x : a) {
        if (f(x)) {
            return x;
        }
    }
    kp_fail(sp, "X0009", "find の条件を満たす要素がありません");
}
template <class R>
inline void kp_grid_check(const std::vector<R>& g, const char* what, kp_span sp) {
    for (std::size_t i = 1; i < g.size(); i++) {
        if (g[i].size() != g[0].size()) {
            kp_fail(sp, "X0019", std::string(what) + " に渡した行の長さがそろっていません (0 行目が " + std::to_string(g[0].size()) + ", " + std::to_string(i) + " 行目が " + std::to_string(g[i].size()) + ")");
        }
    }
}
template <class R>
inline std::vector<R> kp_transpose_c(const std::vector<R>& g, kp_span sp) {
    kp_grid_check<R>(g, "transpose", sp);
    return kp_transpose<R>(g);
}
template <class R>
inline std::vector<R> kp_rotate_cw_c(const std::vector<R>& g, kp_span sp) {
    kp_grid_check<R>(g, "rotate_cw", sp);
    return kp_rotate_cw<R>(g);
}
template <class R>
inline std::vector<R> kp_rotate_ccw_c(const std::vector<R>& g, kp_span sp) {
    kp_grid_check<R>(g, "rotate_ccw", sp);
    return kp_rotate_ccw<R>(g);
}
template <class T>
inline T kp_sum_step(const T& a, const T& b, const char* what, kp_span sp) {
    if constexpr (std::is_same_v<T, i64> || std::is_same_v<T, i128>) {
        T r = 0;
        if (__builtin_add_overflow(a, b, &r)) {
            kp_fail(sp, "X0003", std::string("整数のオーバーフローです (") + what + ")");
        }
        return r;
    } else {
        T r = a + b;
        if constexpr (std::is_floating_point_v<T>) {
            if (std::isnan(r)) {
                kp_fail(sp, "X0019", std::string(what) + " の結果が数になりません（NaN）");
            }
        }
        return r;
    }
}
template <class T>
inline std::vector<T> kp_prefix_c(const std::vector<T>& a, kp_span sp) {
    std::vector<T> r(a.size() + 1);
    for (std::size_t i = 0; i < a.size(); i++) {
        r[i + 1] = kp_sum_step<T>(r[i], a[i], "prefix", sp);
    }
    return r;
}
template <class T>
inline std::vector<std::vector<T>> kp_prefix2d_c(const std::vector<std::vector<T>>& g, kp_span sp) {
    kp_grid_check<std::vector<T>>(g, "prefix2d", sp);
    std::size_t w = g.empty() ? 0 : g[0].size();
    std::vector<std::vector<T>> r(g.size() + 1, std::vector<T>(w + 1));
    for (std::size_t i = 0; i < g.size(); i++) {
        T s = 0;
        for (std::size_t j = 0; j < w; j++) {
            s = kp_sum_step<T>(s, g[i][j], "prefix2d", sp);
            r[i + 1][j + 1] = kp_sum_step<T>(r[i][j + 1], s, "prefix2d", sp);
        }
    }
    return r;
}
