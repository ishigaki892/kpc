struct kp_span {
    int line;
    int col;
};
[[noreturn]] inline void kp_fail(kp_span sp, const std::string& msg) {
    std::cout.flush();
    std::fprintf(stderr, "%s:%d:%d: 実行時エラー: %s\n", kp_src_name, sp.line, sp.col, msg.c_str());
    std::exit(101);
}
inline void kp_warn(kp_span sp, const std::string& msg) {
    std::fprintf(stderr, "%s:%d:%d: 警告: %s\n", kp_src_name, sp.line, sp.col, msg.c_str());
}
[[noreturn]] inline void kp_unreachable(kp_span sp) {
    kp_fail(sp, "到達しないはずの位置に来ました（変換器のバグです）");
}
