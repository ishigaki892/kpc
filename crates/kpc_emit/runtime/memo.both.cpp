// memo fn の入れ物（C++出力 7.3）。ハッシュ版は std::unordered_map を直接使い、探すだけをここに置く。
template <class M>
const typename M::mapped_type* kp_memo_find(const M& m, const typename M::key_type& k) {
    typename M::const_iterator it = m.find(k);
    if (it == m.end()) {
        return nullptr;
    }
    return &it->second;
}
// 配列版 memo[N, M]：値と計算済みの印を 1 本の配列にまとめる。
template <class V>
struct kp_memo_arr {
    std::vector<V> val;
    std::vector<char> done;
    i64 n0 = 0;
    i64 n1 = 0;
    i64 n2 = 0;
};
template <class V>
inline void kp_memo_alloc1(kp_memo_arr<V>& m, i64 a) {
    m.n0 = a;
    m.val.assign((std::size_t)a, V{});
    m.done.assign((std::size_t)a, 0);
}
template <class V>
inline void kp_memo_alloc2(kp_memo_arr<V>& m, i64 a, i64 b) {
    m.n0 = a;
    m.n1 = b;
    m.val.assign((std::size_t)(a * b), V{});
    m.done.assign((std::size_t)(a * b), 0);
}
template <class V>
inline void kp_memo_alloc3(kp_memo_arr<V>& m, i64 a, i64 b, i64 c) {
    m.n0 = a;
    m.n1 = b;
    m.n2 = c;
    m.val.assign((std::size_t)(a * b * c), V{});
    m.done.assign((std::size_t)(a * b * c), 0);
}
template <class V>
inline std::size_t kp_memo_idx1(const kp_memo_arr<V>& m, i64 i) {
    (void)m;
    return (std::size_t)i;
}
template <class V>
inline std::size_t kp_memo_idx2(const kp_memo_arr<V>& m, i64 i, i64 j) {
    return (std::size_t)(i * m.n1 + j);
}
template <class V>
inline std::size_t kp_memo_idx3(const kp_memo_arr<V>& m, i64 i, i64 j, i64 k) {
    return (std::size_t)((i * m.n1 + j) * m.n2 + k);
}
template <class V>
inline void kp_memo_reset(kp_memo_arr<V>& m) {
    std::fill(m.done.begin(), m.done.end(), 0);
}
