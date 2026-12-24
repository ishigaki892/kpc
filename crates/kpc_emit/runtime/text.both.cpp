inline i64 kp_str_count(const std::string& s, const std::string& t) {
    i64 n = 0;
    std::size_t i = 0;
    while (!t.empty() && (i = s.find(t, i)) != std::string::npos) {
        n++;
        i += t.size();
    }
    return n;
}
inline i64 kp_str_index_or(const std::string& s, const std::string& t, i64 d) {
    std::size_t i = s.find(t);
    return i == std::string::npos ? d : (i64)i;
}
inline i64 kp_str_index(const std::string& s, const std::string& t) {
    return kp_str_index_or(s, t, -1);
}
inline std::string kp_str_replace(const std::string& s, const std::string& a, const std::string& b) {
    if (a.empty()) {
        return s;
    }
    std::string r;
    std::size_t i = 0;
    std::size_t j;
    while ((j = s.find(a, i)) != std::string::npos) {
        r.append(s, i, j - i);
        r += b;
        i = j + a.size();
    }
    r.append(s, i);
    return r;
}
inline std::vector<std::string> kp_str_split(const std::string& s, const std::string& t) {
    std::vector<std::string> r;
    std::size_t i = 0;
    std::size_t j;
    while (!t.empty() && (j = s.find(t, i)) != std::string::npos) {
        r.push_back(s.substr(i, j - i));
        i = j + t.size();
    }
    r.push_back(s.substr(i));
    return r;
}
inline std::string kp_str_join(const std::string& t, const std::vector<std::string>& a) {
    std::string r;
    for (std::size_t i = 0; i < a.size(); i++) {
        if (i > 0) {
            r += t;
        }
        r += a[i];
    }
    return r;
}
inline bool kp_char_is_digit(char c) {
    return '0' <= c && c <= '9';
}
inline bool kp_char_is_upper(char c) {
    return 'A' <= c && c <= 'Z';
}
inline bool kp_char_is_lower(char c) {
    return 'a' <= c && c <= 'z';
}
inline bool kp_char_is_alpha(char c) {
    return kp_char_is_upper(c) || kp_char_is_lower(c);
}
inline std::string kp_str_upper(std::string s) {
    for (char& c : s) {
        if (kp_char_is_lower(c)) {
            c = (char)(c - 'a' + 'A');
        }
    }
    return s;
}
inline std::string kp_str_lower(std::string s) {
    for (char& c : s) {
        if (kp_char_is_upper(c)) {
            c = (char)(c - 'A' + 'a');
        }
    }
    return s;
}
// 数字の文字列を整数にする。先頭に符号を 1 つ書ける。
template <class T>
inline T kp_str_to_int(const std::string& s) {
    std::size_t i = !s.empty() && (s[0] == '-' || s[0] == '+') ? 1 : 0;
    bool neg = i == 1 && s[0] == '-';
    T r = 0;
    for (; i < s.size(); i++) {
        T d = (T)(s[i] - '0');
        r = r * 10 + (neg ? -d : d);
    }
    return r;
}
// f 文字列の桁数の指定。`:0N` は符号も含めて N 文字になるまで 0 を補い、`:.N` は小数点以下 N 桁にする。
inline std::string kp_fmt_zero(const std::string& s, i64 n) {
    std::size_t i = !s.empty() && s[0] == '-' ? 1 : 0;
    if ((i64)s.size() >= n) {
        return s;
    }
    return s.substr(0, i) + std::string((std::size_t)n - s.size(), '0') + s.substr(i);
}
template <class T>
inline std::string kp_fmt_prec(T x, i64 n) {
    std::ostringstream o;
    o << std::fixed << std::setprecision((int)n) << x;
    return o.str();
}
