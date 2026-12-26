// 利用者の `fn <` が a < b と b < a の両方で true を返した（並べ替えや set が壊れる）。
[[noreturn]] inline void kp_less_fail(kp_span sp) {
    kp_fail(sp, "X0023", "`fn <` が a < b と b < a の両方で true を返しました");
}
