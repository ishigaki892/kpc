// dbg(x, …)：位置と式と値を標準エラー出力に 1 行で書く（仕様書「dbg」）。提出用では呼び出しごと消える。
inline void kp_dbg(kp_span sp, const std::string& body) {
    std::cout.flush();
    std::fprintf(stderr, "%s:%d:%d: dbg: %s\n", kp_src_name, sp.line, sp.col, body.c_str());
}
