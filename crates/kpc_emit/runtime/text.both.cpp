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
