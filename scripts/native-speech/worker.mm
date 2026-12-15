// macOS JSON-lines adapter. Each process owns one loaded model.
#include "c-api.h"
#ifdef PODCAST_PIPELINE_TRACE
#include <sys/resource.h>
#endif
#ifndef PODCAST_ASR_TRACE
#include "ort.h"
#endif
#import <Foundation/Foundation.h>
#include <algorithm>
#include <iostream>
#include <numeric>
#include <unistd.h>
#include <vector>
using namespace std;
#ifdef PODCAST_ASR_TRACE
#include "asr-trace.h"
#else
#define ASR_TIME(expr) do {} while (0)
static auto o = OrtGetApiBase()->GetApi(ORT_API_VERSION);
static void ok(OrtStatus *s) {
  if (s) {
    fprintf(stderr, "%s\n", o->GetErrorMessage(s));
    exit(1);
  }
}
#endif
static NSDictionary *segment(NSString *text, int start, int end) {
  return @{@"text" : text, @"startMs" : @(start), @"endMs" : @(end)};
}
static NSDictionary *recognize(const SherpaOnnxOfflineRecognizer *r,
                               const SherpaOnnxWave *w, NSDictionary *q) {
  auto stream = SherpaOnnxCreateOfflineStream(r);
  SherpaOnnxAcceptWaveformOffline(stream, 16000, w->samples, w->num_samples);
  ASR_TIME(trace.accept = trace.lap());
  SherpaOnnxDecodeOfflineStream(r, stream);
  ASR_TIME(trace.decode = trace.lap());
  auto raw = SherpaOnnxGetOfflineStreamResultAsJson(stream);
  if (!raw)
    exit(2);
  NSDictionary *result = [NSJSONSerialization
      JSONObjectWithData:[NSData dataWithBytes:raw length:strlen(raw)]
                 options:0
                   error:nil];
  SherpaOnnxDestroyOfflineStreamResultJson(raw);
  SherpaOnnxDestroyOfflineStream(stream);
  NSArray *tokens = result[@"tokens"], *times = result[@"timestamps"];
  int duration = w->num_samples / 16, left = [q[@"ownedStartMs"] intValue],
      right = min(duration, [q[@"ownedEndMs"] intValue]);
  NSMutableArray *items = [NSMutableArray array];
  NSMutableString *group = [NSMutableString string];
  int first = 0, last = 0;
  NSCharacterSet *space = NSCharacterSet.whitespaceAndNewlineCharacterSet;
  for (NSUInteger i = 0; i < min(tokens.count, times.count); i++) {
    int t = lround([times[i] doubleValue] * 1000);
    if (t < left || t >= right)
      continue;
    NSString *token = tokens[i];
    if ([token stringByTrimmingCharactersInSet:space].length) {
      if (group.length && t - last >= 400) {
        [items addObject:segment([group stringByTrimmingCharactersInSet:space],
                                 first, min(right, last + 120))];
        [group setString:@""];
      }
    } else if (!group.length)
      continue;
    if (!group.length)
      first = t;
    [group appendString:token];
    last = t;
  }
  if (group.length)
    [items addObject:segment([group stringByTrimmingCharactersInSet:space],
                             first, min(right, last + 120))];
  if (!times.count && left == 0 && right == duration &&
      [result[@"text"] length])
    [items addObject:segment(result[@"text"], 0, right)];
  NSString *emotion = [[result[@"emotion"] lowercaseString]
      stringByTrimmingCharactersInSet:
          [NSCharacterSet characterSetWithCharactersInString:@"<|>"]];
  NSArray *annotations = @[];
  if (items.count && emotion &&
      [@[ @"happy", @"sad", @"angry", @"fearful", @"disgusted", @"surprised" ]
          containsObject:emotion])
    annotations = @[ @{
      @"kind" : @"emotion",
      @"value" : emotion,
      @"startMs" : @(left),
      @"endMs" : @(right)
    } ];
  return @{@"items" : items, @"annotations" : annotations};
}

#ifndef PODCAST_ASR_TRACE
static NSDictionary *intervals(float *y, size_t len, NSArray *units, int n,
                               bool vad) {
  NSMutableArray *items = [NSMutableArray array];
  if (vad) {
    int begin = -1, end = -1;
    for (int i = 0; i < len; i++) {
      if (y[i] >= .5) {
        end = -1;
        if (begin < 0)
          begin = i;
      }
      if (y[i] < .35 && begin >= 0) {
        if (end < 0)
          end = i;
        if (i - end >= 5) {
          [items addObject:@{
            @"startMs" : @(begin * 32),
            @"endMs" : @(end * 32)
          }];
          begin = end = -1;
        }
      }
    }
    if (begin >= 0 && begin * 32 < n / 16)
      [items addObject:@{@"startMs" : @(begin * 32), @"endMs" : @(n / 16)}];
    return @{@"spans" : items};
  }
  int count = (int)units.count;
  float total = accumulate(y, y + len, 0.f);
  if (!(total > 0) || count == 0)
    return @{@"items" : @[]};
  float scale = (count + 1) / total, sum = 0;
  vector<int> f;
  // Match FunASR CIF threshold and -1.5 frame offset.
  for (int i = 0; i < len; i++) {
    sum += y[i] * scale;
    if (sum >= .9999f) {
      f.push_back(i * 20 - 30);
      sum -= .9999f;
    }
  }
  if (f.size() != count + 1)
    return @{@"items" : @[]};
  for (int i = 1; i < f.size(); i++) {
    int b = f[i - 1], e = min(b + 240, f[i]);
    if (i + 1 == f.size() && e == f[i])
      e = (int(len) * 20 - f[i] > 100) ? (int(len) * 20 + f[i]) / 2
                                       : int(len) * 20;
    if (e <= max(0, b))
      return @{@"items" : @[]};
    [items addObject:segment(units[i - 1], max(0, b), e)];
  }
  return @{@"items" : items};
}
#endif
int main(int argc, char **argv) {
#ifdef PODCAST_ARM_MATRIX
  const char *sherpa = SherpaOnnxGetVersionStr();
  const char *ort = OrtGetApiBase()->GetVersionString();
  if (!o || !sherpa || !ort ||
      (string(sherpa) != "1.13.4" && string(sherpa) != "v1.13.4") ||
      string(ort) != "1.24.4")
    return 2;
  if (argc == 2 && string(argv[1]) == "--matrix-runtime") {
    cout << "1.13.4/1.24.4" << endl;
    return 0;
  }
#endif
#ifdef PODCAST_ASR_TRACE
  if ((argc != 4 && argc != 5) || string(argv[1]) != "transcribe" ||
      (string(argv[3]) != "4" && string(argv[3]) != "6"))
    return 2;
  trace.threads = argv[3][0] - '0';
  string provider = "cpu";
  if (argc == 5) {
    if (trace.threads != 4)
      return 2;
    // Keep diagnostic traces bounded even if an input has unusually many cuts.
    rlimit cap{};
    if (getrlimit(RLIMIT_FSIZE, &cap))
      return 2;
    cap.rlim_cur = min<rlim_t>(cap.rlim_cur, 192ULL << 20);
    if (setrlimit(RLIMIT_FSIZE, &cap))
      return 2;
    provider += string(":") + argv[4];
  }
#elif defined(PODCAST_PIPELINE_TRACE)
  if (argc != 5 || (string(argv[3]) != "1" && string(argv[3]) != "2" &&
                    string(argv[3]) != "4") ||
      (string(argv[4]) != "4" && string(argv[4]) != "6"))
    return 2;
  int configured = 0;
#else
  if (argc != 3)
    return 2;
#endif
  if (chdir(argv[2]))
    return 2;
  string mode = argv[1];
  const SherpaOnnxOfflineRecognizer *r = nullptr;
  const SherpaOnnxOfflinePunctuation *p = nullptr;
#ifndef PODCAST_ASR_TRACE
  OrtEnv *env;
  OrtSessionOptions *opts;
  OrtSession *session;
  OrtMemoryInfo *mem;
#endif
  if (mode == "transcribe") {
    SherpaOnnxOfflineRecognizerConfig c{};
    c.feat_config.sample_rate = 16000;
    c.feat_config.feature_dim = 80;
    c.model_config.sense_voice.model = "model.int8.onnx";
    c.model_config.sense_voice.language = "zh";
    c.model_config.tokens = "tokens.txt";
    c.model_config.num_threads = 4;
#ifdef PODCAST_PIPELINE_TRACE
    c.model_config.num_threads = argv[4][0] - '0';
    configured = c.model_config.num_threads;
#endif
    ASR_TIME(c.model_config.num_threads = trace.threads);
    c.model_config.provider = "cpu";
    ASR_TIME(c.model_config.provider = provider.c_str());
    c.decoding_method = "greedy_search";
    ASR_TIME(trace.start());
    r = SherpaOnnxCreateOfflineRecognizer(&c);
    ASR_TIME(trace.init = trace.lap());
    if (!r)
      return 2;
#ifndef PODCAST_ASR_TRACE
  } else if (mode == "punctuate") {
    SherpaOnnxOfflinePunctuationConfig c{};
    c.model.ct_transformer = "punc.onnx";
    c.model.num_threads = 1;
#ifdef PODCAST_PIPELINE_TRACE
    configured = c.model.num_threads;
#endif
    c.model.provider = "cpu";
    p = SherpaOnnxCreateOfflinePunctuation(&c);
    if (!p)
      return 2;
  } else {
    ok(o->CreateEnv(ORT_LOGGING_LEVEL_ERROR, "podcast", &env));
    ok(o->CreateSessionOptions(&opts));
    int intraOp = mode == "vad" ? 1 : 4;
#ifdef PODCAST_PIPELINE_TRACE
    if (mode == "align")
      intraOp = argv[3][0] - '0';
    configured = intraOp;
#endif
    ok(o->SetIntraOpNumThreads(opts, intraOp));
    ok(o->CreateSession(env, (mode + ".onnx").c_str(), opts, &session));
    ok(o->CreateCpuMemoryInfo(OrtArenaAllocator, OrtMemTypeDefault, &mem));
#endif
  }

  string line;
  while (getline(cin, line)) {
    @autoreleasepool {
      NSDictionary *q = [NSJSONSerialization
          JSONObjectWithData:[NSData dataWithBytes:line.data()
                                            length:line.size()]
                     options:0
                       error:nil];
      NSDictionary *reply = nil;
      if ([q isKindOfClass:NSDictionary.class] &&
          [q[@"op"] isEqual:@(argv[1])]) {
        if (p && [q[@"text"] isKindOfClass:NSString.class]) {
          auto str =
              SherpaOfflinePunctuationAddPunct(p, [q[@"text"] UTF8String]);
          if (str) {
            reply = @{@"text" : @(str)};
            SherpaOfflinePunctuationFreeText(str);
          }
        } else if (!p && [q[@"audio"] isKindOfClass:NSString.class]) {
          ASR_TIME(trace.beginRequest());
          auto w = SherpaOnnxReadWave([q[@"audio"] fileSystemRepresentation]);
          ASR_TIME(trace.read = trace.lap());
          if (w && w->sample_rate == 16000 && w->num_samples > 0) {
            int n = w->num_samples;
            if (r)
              reply = recognize(r, w, q);
#ifndef PODCAST_ASR_TRACE
            else if (mode == "align" && n < 400)
              reply = @{@"items" : @[]};
            else {
              bool vad = mode == "vad";
              int frames = n / 512 + 1;
              vector<float> x(w->samples, w->samples + n), h(128), c(128);
              OrtValue *in[3] = {}, *out = nullptr;
              auto tensor = [&](int i, vector<float> &v,
                                vector<int64_t> shape) {
                ok(o->CreateTensorWithDataAsOrtValue(
                    mem, v.data(), v.size() * 4, shape.data(), shape.size(),
                    ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &in[i]));
              };
              if (vad) {
                x.assign(frames * 576, 0);
                for (int i = 0; i < frames; i++)
                  for (int j = 0; j < 576; j++) {
                    int k = i * 512 + j - 64;
                    if (k >= 0 && k < n)
                      x[i * 576 + j] = w->samples[k];
                  }
                fill(x.begin() + (frames - 1) * 576 + 512, x.end(), 0);
                tensor(0, x, {frames, 576});
                tensor(1, h, {1, 1, 128});
                tensor(2, c, {1, 1, 128});
              } else
                tensor(0, x, {n});
              const char *names[] = {vad ? "input" : "audio", "h", "c"};
              OrtAllocator *alloc;
              ok(o->GetAllocatorWithDefaultOptions(&alloc));
              char *name;
              ok(o->SessionGetOutputName(session, 0, alloc, &name));
              const char *output = name;
              ok(o->Run(session, nullptr, names, in, vad ? 3 : 1, &output, 1,
                        &out));
              float *y;
              ok(o->GetTensorMutableData(out, (void **)&y));
              OrtTensorTypeAndShapeInfo *info;
              ok(o->GetTensorTypeAndShape(out, &info));
              size_t len;
              ok(o->GetTensorShapeElementCount(info, &len));

              reply = intervals(y, len, q[@"units"], n, vad);
              for (auto v : in)
                if (v)
                  o->ReleaseValue(v);
              o->ReleaseValue(out);
              o->ReleaseTensorTypeAndShapeInfo(info);
              alloc->Free(alloc, name);
            }
#endif
          }
          if (w)
            SherpaOnnxFreeWave(w);
          ASR_TIME(trace.result = trace.lap());
          ASR_TIME(if (reply) reply = trace.finish(reply));
        }
      }
#ifdef PODCAST_PIPELINE_TRACE
      if (reply) {
        NSMutableDictionary *reported = [reply mutableCopy];
        reported[@"configuredThreads"] = @(configured);
        struct rusage usage {};
        if (!getrusage(RUSAGE_SELF, &usage))
          reported[@"peakRssBytes"] = @(usage.ru_maxrss);
        reply = reported;
      }
#endif
      NSData *data = [NSJSONSerialization
          dataWithJSONObject:reply ?: @{@"error" : @"无法处理这段输入。"}
                     options:0
                       error:nil];
      cout.write((const char *)data.bytes, data.length) << endl;
    }
  }
#ifdef PODCAST_ASR_TRACE
  SherpaOnnxDestroyOfflineRecognizer(r);
#endif
}
