// rd-trigger: ask a running RenderDoc-injected program to capture a frame, with no key press.
// Built against RenderDoc 1.46's replay API headers; links the host's librenderdoc.so.
// Usage: rd-trigger [--delay SECONDS] [--frames N] [--wait SECONDS]
#include <cerrno>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <thread>
#include <unistd.h>
#include "renderdoc_replay.h"

// Mark this as a replay program so the library does not make it a capture target itself.
REPLAY_PROGRAM_MARKER()

static void sleep_s(double s) { std::this_thread::sleep_for(std::chrono::duration<double>(s)); }

// Parse a whole number in [lo, hi]; false on junk, overflow, NaN or out of range.
static bool num(const char *s, double lo, double hi, double &out) {
  char *end = nullptr;
  errno = 0;
  double v = strtod(s, &end);
  if (end == s || *end || errno || !(v >= lo && v <= hi)) return false;
  out = v;
  return true;
}

int main(int argc, char **argv) {
  double delay = 0, wait = 60, nframes = 1;
  bool ok = true;
  for (int i = 1; i < argc && ok; i++) {
    if (i + 1 >= argc) ok = false;
    else if (!strcmp(argv[i], "--delay")) ok = num(argv[++i], 0, 86400, delay);
    else if (!strcmp(argv[i], "--frames")) ok = num(argv[++i], 1, 1000, nframes) && nframes == (uint32_t)nframes;
    else if (!strcmp(argv[i], "--wait")) ok = num(argv[++i], 1, 86400, wait);
    else ok = false;
  }
  if (!ok) { fprintf(stderr, "usage: rd-trigger [--delay SECONDS] [--frames N (1-1000)] [--wait SECONDS (>= 1)]\n"); return 2; }
  uint32_t frames = (uint32_t)nframes;
  if (delay > 0) { fprintf(stderr, "rd-trigger: capturing in %.0f s\n", delay); sleep_s(delay); }

  GlobalEnvironment env;
  env.enumerateGPUs = false;
  RENDERDOC_InitialiseReplay(env, rdcarray<rdcstr>());

  // Use the newest target: the game, not a launcher that may also have the layer loaded.
  // Skip our own process in case the marker is not honoured.
  uint32_t ident = 0, last = 0;
  while ((ident = RENDERDOC_EnumerateRemoteTargets(rdcstr(), ident)) != 0) {
    ITargetControl *probe = RENDERDOC_CreateTargetControl(rdcstr(), ident, rdcstr("rd-trigger"), false);
    if (probe) {
      if (probe->Connected() && probe->GetPID() != (uint32_t)getpid()) last = ident;
      probe->Shutdown();
    }
  }
  if (last == 0) {
    fprintf(stderr, "rd-trigger: no program with RenderDoc loaded is running\n");
    RENDERDOC_ShutdownReplay();
    return 1;
  }
  ITargetControl *tc = RENDERDOC_CreateTargetControl(rdcstr(), last, rdcstr("rd-trigger"), true);
  if (!tc || !tc->Connected()) {
    fprintf(stderr, "rd-trigger: could not connect to target %u\n", last);
    RENDERDOC_ShutdownReplay();
    return 1;
  }
  fprintf(stderr, "rd-trigger: connected to %s (pid %u)\n", tc->GetTarget().c_str(), tc->GetPID());
  tc->TriggerCapture(frames);

  int rc = 1;
  auto end = std::chrono::steady_clock::now() + std::chrono::duration<double>(wait);
  while (std::chrono::steady_clock::now() < end && tc->Connected()) {
    TargetControlMessage msg = tc->ReceiveMessage(nullptr);
    if (msg.type == TargetControlMessageType::NewCapture) {
      printf("%s\n", msg.newCapture.path.c_str());
      rc = 0;
      if (--frames == 0) break;
    } else if (msg.type == TargetControlMessageType::Disconnected) {
      break;
    }
    sleep_s(0.05);
  }
  if (rc != 0) fprintf(stderr, "rd-trigger: no capture reported within %.0f s\n", wait);
  tc->Shutdown();
  RENDERDOC_ShutdownReplay();
  return rc;
}
