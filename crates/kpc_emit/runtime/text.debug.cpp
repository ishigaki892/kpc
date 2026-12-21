inline void kp_str_check_pat(const std::string& t, const char* what, kp_span sp) {
    if (t.empty()) {
        kp_fail(sp, "X0019", std::string(what) + " に空の文字列は渡せません");
    }
}
inline i64 kp_str_count_c(const std::string& s, const std::string& t, kp_span sp) {
    kp_str_check_pat(t, "count", sp);
    return kp_str_count(s, t);
}
inline std::string kp_str_replace_c(const std::string& s, const std::string& a, const std::string& b, kp_span sp) {
    kp_str_check_pat(a, "replace の第 1 引数", sp);
    return kp_str_replace(s, a, b);
}
inline std::vector<std::string> kp_str_split_c(const std::string& s, const std::string& t, kp_span sp) {
    kp_str_check_pat(t, "split", sp);
    return kp_str_split(s, t);
}
inline i64 kp_str_index_or_c(const std::string& s, const std::string& t, i64 d, kp_span sp) {
    kp_str_check_pat(t, "index", sp);
    return kp_str_index_or(s, t, d);
}
inline i64 kp_str_index_c(const std::string& s, const std::string& t, kp_span sp) {
    kp_str_check_pat(t, "index", sp);
    i64 i = kp_str_index(s, t);
    if (i < 0) {
        kp_fail(sp, "X0009", "index で探した文字列 \"" + t + "\" がありません");
    }
    return i;
}
