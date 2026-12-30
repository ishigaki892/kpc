// adj4 / adj8：上から時計回り（DIR4・DIR8 と同じ順）。adj4 は 1 つおきに使う。
constexpr i64 kp_adj_di[8] = {-1, -1, 0, 1, 1, 1, 0, -1};
constexpr i64 kp_adj_dj[8] = {0, 1, 1, 1, 0, -1, -1, -1};
inline i64 kp_adj_to(i64 x, i64 d) {
    return (i64)((unsigned long long)x + (unsigned long long)d);
}
template <class G>
inline bool kp_in_grid(const G& g, i64 i, i64 j) {
    return 0 <= i && i < (i64)g.size() && 0 <= j && j < (i64)g[i].size();
}
