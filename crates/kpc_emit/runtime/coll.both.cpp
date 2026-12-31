template <class T>
inline T kp_vec_pop(std::vector<T>& a) {
    T x = std::move(a.back());
    a.pop_back();
    return x;
}
template <class T>
inline bool kp_chmin(T& a, const T& b) {
    if (b < a) {
        a = b;
        return true;
    }
    return false;
}
template <class T>
inline bool kp_chmax(T& a, const T& b) {
    if (a < b) {
        a = b;
        return true;
    }
    return false;
}
template <class T, class C>
inline bool kp_chmin_by(T& a, const T& b) {
    if (C{}(b, a)) {
        a = b;
        return true;
    }
    return false;
}
template <class T, class C>
inline bool kp_chmax_by(T& a, const T& b) {
    if (C{}(a, b)) {
        a = b;
        return true;
    }
    return false;
}
template <class C, class T>
inline bool kp_contains(const C& c, const T& x) {
    return std::find(c.begin(), c.end(), x) != c.end();
}
template <class T>
inline T kp_deq_pop_front(std::deque<T>& a) {
    T x = std::move(a.front());
    a.pop_front();
    return x;
}
template <class T>
inline T kp_deq_pop_back(std::deque<T>& a) {
    T x = std::move(a.back());
    a.pop_back();
    return x;
}
template <class H>
inline typename H::value_type kp_heap_pop(H& h) {
    typename H::value_type x = h.top();
    h.pop();
    return x;
}
template <class T>
inline T kp_some_get(const std::optional<T>& o) {
    return *o;
}
template <class T>
inline T kp_some_get_or(const std::optional<T>& o, const T& d) {
    return o.has_value() ? *o : d;
}
template <class H>
inline typename H::value_type kp_heap_top(const H& h) {
    return h.top();
}
template <class H>
inline H kp_heap_of(std::initializer_list<typename H::value_type> xs) {
    H h;
    for (const typename H::value_type& x : xs) {
        h.push(x);
    }
    return h;
}
template <class O>
inline O kp_ordset_of(std::initializer_list<typename O::key_type> xs) {
    O s;
    for (const typename O::key_type& x : xs) {
        s.insert(x);
    }
    return s;
}
template <class M>
inline M kp_map_of(std::initializer_list<std::pair<typename M::key_type, typename M::mapped_type>> xs) {
    M m;
    for (const std::pair<typename M::key_type, typename M::mapped_type>& x : xs) {
        m.insert_or_assign(x.first, x.second);
    }
    return m;
}
template <class S>
inline typename S::key_type kp_set_min(const S& s) {
    return *s.begin();
}
template <class S>
inline typename S::key_type kp_set_max(const S& s) {
    return *std::prev(s.end());
}
template <class S>
inline typename S::key_type kp_set_ge(const S& s, const typename S::key_type& x) {
    return *s.lower_bound(x);
}
template <class S>
inline typename S::key_type kp_set_gt(const S& s, const typename S::key_type& x) {
    return *s.upper_bound(x);
}
template <class S>
inline typename S::key_type kp_set_le(const S& s, const typename S::key_type& x) {
    return *std::prev(s.upper_bound(x));
}
template <class S>
inline typename S::key_type kp_set_lt(const S& s, const typename S::key_type& x) {
    return *std::prev(s.lower_bound(x));
}
template <class S>
inline typename S::key_type kp_set_ge_or(const S& s, const typename S::key_type& x, const typename S::key_type& d) {
    typename S::const_iterator it = s.lower_bound(x);
    return it == s.end() ? d : *it;
}
template <class S>
inline typename S::key_type kp_set_gt_or(const S& s, const typename S::key_type& x, const typename S::key_type& d) {
    typename S::const_iterator it = s.upper_bound(x);
    return it == s.end() ? d : *it;
}
template <class S>
inline typename S::key_type kp_set_le_or(const S& s, const typename S::key_type& x, const typename S::key_type& d) {
    typename S::const_iterator it = s.upper_bound(x);
    return it == s.begin() ? d : *std::prev(it);
}
template <class S>
inline typename S::key_type kp_set_lt_or(const S& s, const typename S::key_type& x, const typename S::key_type& d) {
    typename S::const_iterator it = s.lower_bound(x);
    return it == s.begin() ? d : *std::prev(it);
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_entry(typename M::const_iterator it) {
    return std::pair<typename M::key_type, typename M::mapped_type>{it->first, it->second};
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_ge(const M& m, const typename M::key_type& k) {
    return kp_map_entry<M>(m.lower_bound(k));
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_gt(const M& m, const typename M::key_type& k) {
    return kp_map_entry<M>(m.upper_bound(k));
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_le(const M& m, const typename M::key_type& k) {
    return kp_map_entry<M>(std::prev(m.upper_bound(k)));
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_lt(const M& m, const typename M::key_type& k) {
    return kp_map_entry<M>(std::prev(m.lower_bound(k)));
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_ge_or(const M& m, const typename M::key_type& k, const std::pair<typename M::key_type, typename M::mapped_type>& d) {
    typename M::const_iterator it = m.lower_bound(k);
    return it == m.end() ? d : kp_map_entry<M>(it);
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_gt_or(const M& m, const typename M::key_type& k, const std::pair<typename M::key_type, typename M::mapped_type>& d) {
    typename M::const_iterator it = m.upper_bound(k);
    return it == m.end() ? d : kp_map_entry<M>(it);
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_le_or(const M& m, const typename M::key_type& k, const std::pair<typename M::key_type, typename M::mapped_type>& d) {
    typename M::const_iterator it = m.upper_bound(k);
    return it == m.begin() ? d : kp_map_entry<M>(std::prev(it));
}
template <class M>
inline std::pair<typename M::key_type, typename M::mapped_type> kp_map_lt_or(const M& m, const typename M::key_type& k, const std::pair<typename M::key_type, typename M::mapped_type>& d) {
    typename M::const_iterator it = m.lower_bound(k);
    return it == m.begin() ? d : kp_map_entry<M>(std::prev(it));
}
template <class S>
inline void kp_ms_remove_one(S& s, const typename S::key_type& x) {
    typename S::iterator it = s.find(x);
    if (it != s.end()) {
        s.erase(it);
    }
}
template <class O>
inline bool kp_oset_contains(const O& s, const typename O::key_type& x) {
    return s.find(x) != s.end();
}
template <class O>
inline typename O::key_type kp_oset_kth(const O& s, i64 i) {
    return *s.find_by_order((std::size_t)i);
}
template <class M>
inline const typename M::mapped_type& kp_map_cref(const M& m, const typename M::key_type& k) {
    static const typename M::mapped_type def{};
    typename M::const_iterator it = m.find(k);
    return it == m.end() ? def : it->second;
}
template <class M>
inline typename M::mapped_type kp_map_get_or(const M& m, const typename M::key_type& k, const typename M::mapped_type& d) {
    typename M::const_iterator it = m.find(k);
    return it == m.end() ? d : it->second;
}
// C は値の型の比較（C++出力 4.3。char・構造体を含む値も比べられるように）。
template <class M, class C>
inline bool kp_chmin_map(M& m, const typename M::key_type& k, const typename M::mapped_type& v) {
    typename M::iterator it = m.find(k);
    if (it == m.end()) {
        m.emplace(k, v);
        return true;
    }
    if (C{}(v, it->second)) {
        it->second = v;
        return true;
    }
    return false;
}
template <class M, class C>
inline bool kp_chmax_map(M& m, const typename M::key_type& k, const typename M::mapped_type& v) {
    typename M::iterator it = m.find(k);
    if (it == m.end()) {
        m.emplace(k, v);
        return true;
    }
    if (C{}(it->second, v)) {
        it->second = v;
        return true;
    }
    return false;
}
// 構造体を含む要素の `x in a`（配列・deque）。等しさは生成した関数オブジェクト E（C++出力 6.4）。
template <class C, class E>
bool kp_contains_eq(const C& c, const typename C::value_type& x) {
    for (const typename C::value_type& y : c) {
        if (E{}(y, x)) {
            return true;
        }
    }
    return false;
}
// sort_by_key の比較（C++出力 7.1）：キーを取り出すクロージャへのポインタと、キーの比較 Less。
template <class T, class F, class Less>
struct kp_key_less {
    const F* f;
    bool operator()(const T& a, const T& b) const {
        return Less{}((*f)(a), (*f)(b));
    }
};
// sort_by_arg の比較（C++出力 7.1）：先頭の 2 つを (x, y) と見て、x 軸の正の向きから反時計回り。
// 原点は先頭。割り算も小数も使わないので誤差が無い。積は i128 で比べる。
template <class T>
struct kp_arg_less {
    static int half(i64 x, i64 y) {
        if (y != 0) {
            return y > 0 ? 1 : 2;
        }
        return x == 0 ? 0 : (x > 0 ? 1 : 2);
    }
    bool operator()(const T& a, const T& b) const {
        const i64 ax = std::get<0>(a);
        const i64 ay = std::get<1>(a);
        const i64 bx = std::get<0>(b);
        const i64 by = std::get<1>(b);
        const int ha = half(ax, ay);
        const int hb = half(bx, by);
        if (ha != hb) {
            return ha < hb;
        }
        return (i128)ax * by > (i128)ay * bx;
    }
};
