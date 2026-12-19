inline u64 kp_splitmix64(u64 x) {
    x += 0x9e3779b97f4a7c15ULL;
    x = (x ^ (x >> 30)) * 0xbf58476d1ce4e5b9ULL;
    x = (x ^ (x >> 27)) * 0x94d049bb133111ebULL;
    return x ^ (x >> 31);
}
inline const u64 kp_hash_seed = kp_splitmix64((u64)std::chrono::steady_clock::now().time_since_epoch().count() ^ (u64)std::random_device{}());
inline u64 kp_hash_mix(u64 h, u64 x) {
    return kp_splitmix64(h ^ (x + 0x9e3779b97f4a7c15ULL + (h << 6) + (h >> 2)));
}
struct kp_hash_int {
    std::size_t operator()(i64 x) const {
        return (std::size_t)kp_splitmix64((u64)x ^ kp_hash_seed);
    }
};
struct kp_hash_i128 {
    std::size_t operator()(i128 x) const {
        return (std::size_t)kp_hash_mix(kp_splitmix64((u64)x ^ kp_hash_seed), (u64)((unsigned __int128)x >> 64));
    }
};
struct kp_hash_char {
    std::size_t operator()(char x) const {
        return (std::size_t)kp_splitmix64((u64)(unsigned char)x ^ kp_hash_seed);
    }
};
struct kp_hash_bool {
    std::size_t operator()(bool x) const {
        return (std::size_t)kp_splitmix64((u64)x ^ kp_hash_seed);
    }
};
struct kp_hash_str {
    std::size_t operator()(const std::string& s) const {
        u64 h = kp_hash_seed;
        for (char c : s) {
            h = h * 1000003ULL + (u64)(unsigned char)c;
        }
        return (std::size_t)kp_splitmix64(h);
    }
};
