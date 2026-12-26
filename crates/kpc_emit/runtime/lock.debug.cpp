// 回している・要素を ref で渡している・クロージャに渡している間、長さを変えてはいけない入れ物の番地。
struct kp_lock_rec {
    const void* p;
    kp_span at;
};
inline std::vector<kp_lock_rec> kp_locks;
inline std::vector<std::size_t> kp_lock_marks;
[[noreturn]] inline void kp_lock_fail(kp_span sp, kp_span at) {
    kp_fail(sp, "X0022", "使っている途中のコレクションの長さが変わりました（" + std::to_string(at.line) + " 行目で使っています）");
}
inline void kp_lock_begin_c(std::initializer_list<const void*> ps, kp_span sp) {
    kp_lock_marks.push_back(kp_locks.size());
    for (const void* p : ps) {
        kp_locks.push_back(kp_lock_rec{p, sp});
    }
}
inline void kp_lock_end_c(kp_span) {
    while (kp_locks.size() > kp_lock_marks.back()) {
        kp_locks.pop_back();
    }
    kp_lock_marks.pop_back();
}
struct kp_lock_guard {
    kp_lock_guard(std::initializer_list<const void*> ps, kp_span sp) {
        kp_lock_begin_c(ps, sp);
    }
    ~kp_lock_guard() {
        kp_lock_end_c(kp_span{0, 0});
    }
    kp_lock_guard(const kp_lock_guard&) = delete;
    kp_lock_guard& operator=(const kp_lock_guard&) = delete;
};
// p から size バイトの場所（入れ物か、入れ物を含む構造体など）の長さを変える前に呼ぶ。
inline void kp_touch_c(const void* p, std::size_t size, kp_span sp) {
    std::uintptr_t a = reinterpret_cast<std::uintptr_t>(p);
    for (const kp_lock_rec& r : kp_locks) {
        std::uintptr_t b = reinterpret_cast<std::uintptr_t>(r.p);
        if (a <= b && b - a < size) {
            kp_lock_fail(sp, r.at);
        }
    }
}
// 添字で回すループ（enumerate・zip など）で、要素が無くなっていないかを確かめる。
inline void kp_loop_at_c(i64 i, i64 n, kp_span sp) {
    if (i >= n) {
        kp_lock_fail(sp, sp);
    }
}
// `for x in a` の範囲。次の要素へ進む前に、反復子が無効になっていないかを確かめる。
template <class C>
struct kp_walker {
    const C& c;
    kp_span sp;
    struct iter {
        const kp_walker* w;
        std::size_t n;
        decltype(std::declval<const C&>().begin()) i;
        decltype(std::declval<const C&>().end()) e;
        decltype(auto) operator*() const {
            return *i;
        }
        bool operator!=(const iter&) const {
            return i != e;
        }
        iter& operator++() {
            bool bad = false;
            if constexpr (requires { i._M_singular(); }) {
                bad = i._M_singular() || e._M_singular();
            } else if constexpr (requires { i += 1; }) {
                bad = w->c.size() != n;
            } else {
                bad = w->c.size() < n;
            }
            if (bad) {
                kp_lock_fail(w->sp, w->sp);
            }
            ++i;
            return *this;
        }
    };
    iter begin() const {
        return iter{this, (std::size_t)c.size(), c.begin(), c.end()};
    }
    iter end() const {
        return begin();
    }
};
template <class C>
inline kp_walker<C> kp_walk(const C& c, kp_span sp) {
    return kp_walker<C>{c, sp};
}
