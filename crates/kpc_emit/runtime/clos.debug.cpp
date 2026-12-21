// クロージャの値を呼ぶ前に、作ったものか（既定値のままでないか）を確かめる（C++出力 7.1）。
template <class C>
inline const C& kp_chk_init(const C& c, kp_span sp) {
    if (!c.kp_init) {
        kp_fail(sp, "X0017", "まだ値を入れていないクロージャを呼んでいます");
    }
    return c;
}
