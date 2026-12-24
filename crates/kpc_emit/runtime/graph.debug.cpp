inline void kp_vertex_check(i64 v, i64 n, kp_span sp) {
    if (v < 0 || v >= n) {
        kp_fail(sp, "X0020", "頂点 " + std::to_string(v) + " が範囲外です (頂点数 " + std::to_string(n) + ")");
    }
}
inline std::vector<std::vector<i64>> kp_adj_unw_c(i64 n, const std::vector<std::pair<i64, i64>>& es, bool undirected, kp_span sp) {
    if (n < 0) {
        kp_fail(sp, "X0016", "頂点数 " + std::to_string(n) + " が負です");
    }
    for (const std::pair<i64, i64>& e : es) {
        kp_vertex_check(e.first, n, sp);
        kp_vertex_check(e.second, n, sp);
    }
    return kp_adj_unw(n, es, undirected);
}
inline std::vector<std::vector<std::pair<i64, i64>>> kp_adj_w_c(i64 n, const std::vector<std::tuple<i64, i64, i64>>& es, bool undirected, kp_span sp) {
    if (n < 0) {
        kp_fail(sp, "X0016", "頂点数 " + std::to_string(n) + " が負です");
    }
    for (const std::tuple<i64, i64, i64>& e : es) {
        kp_vertex_check(std::get<0>(e), n, sp);
        kp_vertex_check(std::get<1>(e), n, sp);
    }
    return kp_adj_w(n, es, undirected);
}
inline std::vector<i64> kp_bfs_c(const std::vector<std::vector<i64>>& g, i64 s, kp_span sp) {
    kp_vertex_check(s, (i64)g.size(), sp);
    for (const std::vector<i64>& es : g) {
        for (i64 u : es) {
            kp_vertex_check(u, (i64)g.size(), sp);
        }
    }
    return kp_bfs(g, s);
}
inline std::vector<i64> kp_dijkstra_c(const std::vector<std::vector<std::pair<i64, i64>>>& g, i64 s, kp_span sp) {
    kp_vertex_check(s, (i64)g.size(), sp);
    for (const std::vector<std::pair<i64, i64>>& es : g) {
        for (const std::pair<i64, i64>& e : es) {
            kp_vertex_check(e.first, (i64)g.size(), sp);
            if (e.second < 0) {
                kp_fail(sp, "X0020", "dijkstra に負の重み " + std::to_string(e.second) + " があります");
            }
        }
    }
    // 距離が INF に届くかを調べながら求める（届くと「届かない」と区別できない）
    std::vector<i64> d(g.size(), kp_INF_i64);
    std::priority_queue<std::pair<i64, i64>, std::vector<std::pair<i64, i64>>, std::greater<std::pair<i64, i64>>> pq;
    d[(std::size_t)s] = 0;
    pq.push(std::pair<i64, i64>{0, s});
    while (!pq.empty()) {
        std::pair<i64, i64> t = pq.top();
        pq.pop();
        if (t.first != d[(std::size_t)t.second]) {
            continue;
        }
        for (const std::pair<i64, i64>& e : g[(std::size_t)t.second]) {
            if (e.second >= kp_INF_i64) {
                continue; // 「辺が無い」の印
            }
            i64 nd = 0;
            if (__builtin_add_overflow(t.first, e.second, &nd) || nd >= kp_INF_i64) {
                kp_fail(sp, "X0003", "dijkstra の距離が INF 以上になります (" + std::to_string(t.first) + " + " + std::to_string(e.second) + ")");
            }
            if (nd < d[(std::size_t)e.first]) {
                d[(std::size_t)e.first] = nd;
                pq.push(std::pair<i64, i64>{nd, e.first});
            }
        }
    }
    return d;
}
inline std::vector<i64> kp_toposort_c(const std::vector<std::vector<i64>>& g, kp_span sp) {
    for (const std::vector<i64>& es : g) {
        for (i64 u : es) {
            kp_vertex_check(u, (i64)g.size(), sp);
        }
    }
    return kp_toposort(g);
}
