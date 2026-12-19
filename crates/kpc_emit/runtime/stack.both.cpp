// @stack（C++出力 9.1）：最上位の文を、スタックを広げたスレッドで動かす。
struct kp_stack_arg {
    void (*f)();
};
inline void* kp_stack_entry(void* p) {
    static_cast<kp_stack_arg*>(p)->f();
    return nullptr;
}
inline void kp_run_with_stack(i64 mib, void (*f)()) {
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    pthread_attr_setstacksize(&attr, (std::size_t)mib << 20);
    kp_stack_arg arg{f};
    pthread_t th;
    if (pthread_create(&th, &attr, kp_stack_entry, &arg) != 0) {
        f();
    } else {
        pthread_join(th, nullptr);
    }
    pthread_attr_destroy(&attr);
}
