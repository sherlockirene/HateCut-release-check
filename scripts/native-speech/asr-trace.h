// Only compiled in the isolated diagnostic worker. No filename, text or tokens.
#include <chrono>
#include <sys/resource.h>
struct AsrTrace {
  using Clock = std::chrono::steady_clock;
  Clock::time_point tick;
  int threads = 0;
  double init = 0, read = 0, accept = 0, decode = 0, result = 0;
  double cpuBefore = 0;
  static double cpuMs(const rusage &u) {
    return (u.ru_utime.tv_sec + u.ru_stime.tv_sec) * 1000.0 +
           (u.ru_utime.tv_usec + u.ru_stime.tv_usec) / 1000.0;
  }
  static rusage usage() {
    rusage u{};
    if (getrusage(RUSAGE_SELF, &u))
      exit(2);
    return u;
  }
  void start() { tick = Clock::now(); }
  double lap() {
    auto now = Clock::now();
    double ms = std::chrono::duration<double, std::milli>(now - tick).count();
    tick = now;
    return ms;
  }
  void beginRequest() {
    cpuBefore = cpuMs(usage());
    start();
  }
  NSDictionary *finish(NSDictionary *reply) {
    auto u = usage();
    NSMutableDictionary *out = [reply mutableCopy];
    out[@"asrTrace"] = @{
      @"threads" : @(threads), @"initMs" : @(init), @"readMs" : @(read),
      @"acceptMs" : @(accept), @"decodeMs" : @(decode), @"resultMs" : @(result),
      @"requestCpuMs" : @(cpuMs(u) - cpuBefore), @"processCpuMs" : @(cpuMs(u)),
      @"peakRssBytes" : @(u.ru_maxrss) // bytes on macOS
    };
    init = 0;
    return out;
  }
};
static AsrTrace trace;
#define ASR_TIME(expr) do { expr; } while (0)
