// dbg(x, …)：位置と式と値を標準エラー出力に 1 行で書く（仕様書「dbg」）。提出用では呼び出しごと消える。
inline void kp_dbg(kp_span sp, const std::string& body) {
    std::cout.flush();
    std::fprintf(stderr, "%s:%d:%d: dbg: %s\n", kp_src_name, sp.line, sp.col, body.c_str());
}
// ほかの値の中にある文字列と文字
inline std::string kp_show_str(const std::string& x) {
    return "\"" + x + "\"";
}
inline std::string kp_show_char(char x) {
    return std::string("'") + x + "'";
}
inline std::string kp_show_join(const std::vector<std::string>& v, char l, char r) {
    std::string s(1, l);
    for (std::size_t i = 0; i < v.size(); i++) {
        if (i > 0) {
            s += ", ";
        }
        s += v[i];
    }
    return s + r;
}
// 短い順・辞書順（0 以上の整数なら小さい順）
inline void kp_show_sort(std::vector<std::string>& v) {
    std::sort(v.begin(), v.end(), [](const std::string& a, const std::string& b) {
        return a.size() != b.size() ? a.size() < b.size() : a < b;
    });
}
// 範囲。歩幅が 1 なら l..r、それ以外は [最初, 次, ..., 最後]
template <class R>
std::string kp_show_range(const R& x) {
    if (x.step == 1) {
        return kp_tostr_i128(x.first) + ".." + kp_tostr_i128((i128)x.first + x.count);
    }
    std::string s = "[" + kp_tostr_i128(x.first) + ", " + kp_tostr_i128((i128)x.first + x.step);
    if (x.count > 2) {
        s += (x.count > 3 ? ", ..., " : ", ") + kp_tostr_i128((i128)x.first + (x.count - 1) * x.step);
    }
    return s + "]";
}
