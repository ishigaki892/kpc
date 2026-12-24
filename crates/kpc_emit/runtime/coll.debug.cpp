template <class T>
inline T kp_vec_pop_c(std::vector<T>& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空の配列から pop しました");
    }
    return kp_vec_pop<T>(a);
}
template <class T>
inline T kp_deq_pop_front_c(std::deque<T>& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空の deque から pop_front しました");
    }
    return kp_deq_pop_front<T>(a);
}
template <class T>
inline T kp_deq_pop_back_c(std::deque<T>& a, kp_span sp) {
    if (a.empty()) {
        kp_fail(sp, "X0008", "空の deque から pop_back しました");
    }
    return kp_deq_pop_back<T>(a);
}
template <class H>
inline typename H::value_type kp_heap_pop_c(H& h, kp_span sp) {
    if (h.empty()) {
        kp_fail(sp, "X0008", "空のヒープから pop しました");
    }
    return kp_heap_pop<H>(h);
}
template <class T>
inline T kp_some_get_c(const std::optional<T>& o, kp_span sp) {
    if (!o.has_value()) {
        kp_fail(sp, "X0009", "値の無い option の get です");
    }
    return kp_some_get<T>(o);
}
template <class H>
inline typename H::value_type kp_heap_top_c(const H& h, kp_span sp) {
    if (h.empty()) {
        kp_fail(sp, "X0008", "空のヒープの top です");
    }
    return kp_heap_top<H>(h);
}
template <class S>
inline typename S::key_type kp_set_min_c(const S& s, kp_span sp) {
    if (s.empty()) {
        kp_fail(sp, "X0008", "空のコレクションの min です");
    }
    return kp_set_min<S>(s);
}
template <class S>
inline typename S::key_type kp_set_max_c(const S& s, kp_span sp) {
    if (s.empty()) {
        kp_fail(sp, "X0008", "空のコレクションの max です");
    }
    return kp_set_max<S>(s);
}
template <class S>
inline typename S::key_type kp_set_ge_c(const S& s, const typename S::key_type& x, kp_span sp) {
    if (s.lower_bound(x) == s.end()) {
        kp_fail(sp, "X0009", "ge で要素が見つかりません");
    }
    return kp_set_ge<S>(s, x);
}
template <class S>
inline typename S::key_type kp_set_gt_c(const S& s, const typename S::key_type& x, kp_span sp) {
    if (s.upper_bound(x) == s.end()) {
        kp_fail(sp, "X0009", "gt で要素が見つかりません");
    }
    return kp_set_gt<S>(s, x);
}
template <class S>
inline typename S::key_type kp_set_le_c(const S& s, const typename S::key_type& x, kp_span sp) {
    if (s.upper_bound(x) == s.begin()) {
        kp_fail(sp, "X0009", "le で要素が見つかりません");
    }
    return kp_set_le<S>(s, x);
}
template <class S>
inline typename S::key_type kp_set_lt_c(const S& s, const typename S::key_type& x, kp_span sp) {
    if (s.lower_bound(x) == s.begin()) {
        kp_fail(sp, "X0009", "lt で要素が見つかりません");
    }
    return kp_set_lt<S>(s, x);
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_ge_c(const M& m, const typename M::key_type& k, kp_span sp) {
    if (m.lower_bound(k) == m.end()) {
        kp_fail(sp, "X0009", "ge でキーが見つかりません");
    }
    return kp_map_ge<M>(m, k);
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_gt_c(const M& m, const typename M::key_type& k, kp_span sp) {
    if (m.upper_bound(k) == m.end()) {
        kp_fail(sp, "X0009", "gt でキーが見つかりません");
    }
    return kp_map_gt<M>(m, k);
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_le_c(const M& m, const typename M::key_type& k, kp_span sp) {
    if (m.upper_bound(k) == m.begin()) {
        kp_fail(sp, "X0009", "le でキーが見つかりません");
    }
    return kp_map_le<M>(m, k);
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_lt_c(const M& m, const typename M::key_type& k, kp_span sp) {
    if (m.lower_bound(k) == m.begin()) {
        kp_fail(sp, "X0009", "lt でキーが見つかりません");
    }
    return kp_map_lt<M>(m, k);
}
template <class O>
inline typename O::key_type kp_oset_kth_c(const O& s, i64 i, kp_span sp) {
    if (i < 0 || (u64)i >= (u64)s.size()) {
        kp_fail(sp, "X0001", "kth の添字 " + std::to_string(i) + " が範囲外です (len = " + std::to_string(s.size()) + ")");
    }
    return kp_oset_kth<O>(s, i);
}
