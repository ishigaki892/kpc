// 同じ値を何個でも持てる順序統計木。(値, 通し番号) を pb_ds の木に入れ、組どうしは必ず違う
template <class T, class C>
struct kp_ordmset_less {
    bool operator()(const std::pair<T, i64>& a, const std::pair<T, i64>& b) const {
        if (C{}(a.first, b.first)) {
            return true;
        }
        if (C{}(b.first, a.first)) {
            return false;
        }
        return a.second < b.second;
    }
};
template <class T, class C>
struct kp_ordmset {
    using key_type = T;
    using value_type = T;
    using size_type = std::size_t;
    using tree_type = __gnu_pbds::tree<std::pair<T, i64>, __gnu_pbds::null_type, kp_ordmset_less<T, C>, __gnu_pbds::rb_tree_tag, __gnu_pbds::tree_order_statistics_node_update>;
    struct const_iterator {
        using iterator_category = std::bidirectional_iterator_tag;
        using value_type = T;
        using difference_type = std::ptrdiff_t;
        using pointer = const T*;
        using reference = const T&;
        typename tree_type::const_iterator it{};
        const T& operator*() const {
            return (*it).first;
        }
        const_iterator& operator++() {
            ++it;
            return *this;
        }
        const_iterator operator++(int) {
            const_iterator r = *this;
            ++it;
            return r;
        }
        const_iterator& operator--() {
            --it;
            return *this;
        }
        const_iterator operator--(int) {
            const_iterator r = *this;
            --it;
            return r;
        }
        bool operator==(const const_iterator& o) const {
            return it == o.it;
        }
    };
    tree_type t{};
    i64 next = 0;
    const_iterator begin() const {
        return const_iterator{t.begin()};
    }
    const_iterator end() const {
        return const_iterator{t.end()};
    }
    std::size_t size() const {
        return t.size();
    }
    bool empty() const {
        return t.empty();
    }
    const_iterator lower_bound(const T& x) const {
        return const_iterator{t.lower_bound(std::pair<T, i64>(x, (i64)-1))};
    }
    const_iterator upper_bound(const T& x) const {
        return const_iterator{t.lower_bound(std::pair<T, i64>(x, next))};
    }
    // x 未満の個数
    i64 rank(const T& x) const {
        return (i64)t.order_of_key(std::pair<T, i64>(x, (i64)-1));
    }
    i64 count(const T& x) const {
        return (i64)t.order_of_key(std::pair<T, i64>(x, next)) - rank(x);
    }
    bool contains(const T& x) const {
        const_iterator i = lower_bound(x);
        return i != end() && !C{}(x, *i);
    }
    const_iterator find_by_order(i64 i) const {
        return const_iterator{t.find_by_order((std::size_t)i)};
    }
    void insert(const T& x) {
        t.insert(std::pair<T, i64>(x, next));
        next++;
    }
    void remove_one(const T& x) {
        const_iterator i = lower_bound(x);
        if (i != end() && !C{}(x, *i)) {
            std::pair<T, i64> p = *i.it;
            t.erase(p);
        }
    }
    void remove_all(const T& x) {
        i64 n = count(x);
        for (i64 k = 0; k < n; k++) {
            remove_one(x);
        }
    }
};
