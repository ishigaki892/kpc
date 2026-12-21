struct kp_interval_set {
    using value_type = std::pair<const i64, i64>;
    using const_iterator = std::map<i64, i64>::const_iterator;
    std::map<i64, i64> m;
    i128 total = 0;
    std::map<i64, i64>::const_iterator begin() const {
        return m.begin();
    }
    std::map<i64, i64>::const_iterator end() const {
        return m.end();
    }
    std::size_t size() const {
        return m.size();
    }
    std::map<i64, i64>::const_iterator find(i64 x) const {
        std::map<i64, i64>::const_iterator it = m.upper_bound(x);
        if (it == m.begin()) {
            return m.end();
        }
        --it;
        return it->second > x ? it : m.end();
    }
    bool contains(i64 x) const {
        return find(x) != m.end();
    }
    bool covered(i64 l, i64 r) const {
        if (l >= r) {
            return true;
        }
        std::map<i64, i64>::const_iterator it = find(l);
        return it != m.end() && it->second >= r;
    }
    i64 mex(i64 x) const {
        std::map<i64, i64>::const_iterator it = find(x);
        return it == m.end() ? x : it->second;
    }
    void insert(i64 l, i64 r) {
        if (l >= r) {
            return;
        }
        std::map<i64, i64>::iterator it = m.upper_bound(l);
        if (it != m.begin() && std::prev(it)->second >= l) {
            --it;
            l = it->first;
        }
        while (it != m.end() && it->first <= r) {
            r = std::max(r, it->second);
            total -= (i128)it->second - it->first;
            it = m.erase(it);
        }
        m.emplace_hint(it, l, r);
        total += (i128)r - l;
    }
    void remove(i64 l, i64 r) {
        if (l >= r) {
            return;
        }
        std::map<i64, i64>::iterator it = m.upper_bound(l);
        if (it != m.begin() && std::prev(it)->second > l) {
            --it;
        }
        while (it != m.end() && it->first < r) {
            i64 a = it->first;
            i64 b = it->second;
            total -= (i128)b - a;
            it = m.erase(it);
            if (a < l) {
                m.emplace_hint(it, a, l);
                total += (i128)l - a;
            }
            if (b > r) {
                it = m.emplace_hint(it, r, b);
                total += (i128)b - r;
            }
        }
    }
};
inline std::pair<i64, i64> kp_iv_get_or(const kp_interval_set& s, i64 x, const std::pair<i64, i64>& d) {
    std::map<i64, i64>::const_iterator it = s.find(x);
    return it == s.end() ? d : std::pair<i64, i64>(it->first, it->second);
}
inline std::pair<i64, i64> kp_iv_get(const kp_interval_set& s, i64 x) {
    return kp_iv_get_or(s, x, std::pair<i64, i64>(0, 0));
}
inline i64 kp_iv_covered_len(const kp_interval_set& s) {
    return (i64)s.total;
}
