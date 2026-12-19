// グラフの組み込み（C++出力 8.5）。ACL に無いので自前で持つ。
inline std::vector<std::vector<i64>> kp_adj_unw(i64 n, const std::vector<std::pair<i64, i64>>& es, bool undirected) {
    std::vector<std::vector<i64>> g((std::size_t)n);
    for (const std::pair<i64, i64>& e : es) {
        g[(std::size_t)e.first].push_back(e.second);
        if (undirected) {
            g[(std::size_t)e.second].push_back(e.first);
        }
    }
    return g;
}
inline std::vector<std::vector<std::pair<i64, i64>>> kp_adj_w(i64 n, const std::vector<std::tuple<i64, i64, i64>>& es, bool undirected) {
    std::vector<std::vector<std::pair<i64, i64>>> g((std::size_t)n);
    for (const std::tuple<i64, i64, i64>& e : es) {
        g[(std::size_t)std::get<0>(e)].push_back(std::pair<i64, i64>{std::get<1>(e), std::get<2>(e)});
        if (undirected) {
            g[(std::size_t)std::get<1>(e)].push_back(std::pair<i64, i64>{std::get<0>(e), std::get<2>(e)});
        }
    }
    return g;
}
inline std::vector<i64> kp_bfs(const std::vector<std::vector<i64>>& g, i64 s) {
    std::vector<i64> d(g.size(), -1);
    std::vector<i64> q;
    q.reserve(g.size());
    d[(std::size_t)s] = 0;
    q.push_back(s);
    for (std::size_t h = 0; h < q.size(); ++h) {
        i64 v = q[h];
        for (i64 u : g[(std::size_t)v]) {
            if (d[(std::size_t)u] == -1) {
                d[(std::size_t)u] = d[(std::size_t)v] + 1;
                q.push_back(u);
            }
        }
    }
    return d;
}
inline std::vector<i64> kp_dijkstra(const std::vector<std::vector<std::pair<i64, i64>>>& g, i64 s) {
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
            i64 nd = t.first + e.second;
            if (nd < d[(std::size_t)e.first]) {
                d[(std::size_t)e.first] = nd;
                pq.push(std::pair<i64, i64>{nd, e.first});
            }
        }
    }
    return d;
}
// カーン法。入次数 0 の頂点のうち番号の小さいものから取り出す（C++出力 14.1）。閉路があれば空。
inline std::vector<i64> kp_toposort(const std::vector<std::vector<i64>>& g) {
    std::size_t n = g.size();
    std::vector<i64> indeg(n, 0);
    for (const std::vector<i64>& es : g) {
        for (i64 u : es) {
            indeg[(std::size_t)u] += 1;
        }
    }
    std::priority_queue<i64, std::vector<i64>, std::greater<i64>> q;
    for (std::size_t v = 0; v < n; ++v) {
        if (indeg[v] == 0) {
            q.push((i64)v);
        }
    }
    std::vector<i64> out;
    out.reserve(n);
    while (!q.empty()) {
        i64 v = q.top();
        q.pop();
        out.push_back(v);
        for (i64 u : g[(std::size_t)v]) {
            indeg[(std::size_t)u] -= 1;
            if (indeg[(std::size_t)u] == 0) {
                q.push(u);
            }
        }
    }
    if (out.size() != n) {
        out.clear();
    }
    return out;
}
