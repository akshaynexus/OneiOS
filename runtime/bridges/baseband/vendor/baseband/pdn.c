// SPDX-License-Identifier: MIT
// The session owns the worker. Only that worker touches the WDS handle, the
// transport and the network snapshot. A change of epoch cancels every phase
// (including an already-established call) before a new owner can use mux 8.
#include "pdn.h"
#include "pdn_net.h"
#include "../qmi/qmux_proxy.h"

#include <arpa/inet.h>
#include <errno.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

enum { PDN_MUX_ID = QMUX_DATA_MUX_BASE + 1, APN_SIZE = 101 };

// Seconds. The tests shorten these.
#ifndef PDN_CHECK_SECONDS
#define PDN_CHECK_SECONDS 5      // read queued indications from the local socket: no modem traffic
#define PDN_QUERY_CHECKS 12      // ask the modem on every Nth check, in case an indication was missed
#define PDN_RECONNECT_SECONDS 2  // after the network dropped a call that had lasted
#define PDN_STABLE_SECONDS 60    // a call that lasted this long starts the retries over
#define PDN_RETRY_SECONDS 60
#define PDN_RETRY_MAX_SECONDS 600
#endif
struct attach {
    int sub;
    bool sole;
    char apn[APN_SIZE];
};

struct br_pdn {
    pthread_mutex_t mu;
    pthread_cond_t changed;
    pthread_t worker;
    struct br_pdn_net guest_net;
    char *scratch;
    unsigned slot;
    struct attach by_slot[2];
    bool radio, enabled, guest, stopping, busy, release_failed;
    uint64_t epoch;
};

// Only the attach APN TLV, never a printable substring of another field.
// Accept plain and length-prefixed network names, including single labels.
static bool parse_apn(const uint8_t *v, size_t n, char out[APN_SIZE]) {
    if (!v || !n) return false;
    if (v[0] == n - 1) { ++v; --n; }
    if (!n || n >= APN_SIZE) return false;
    size_t label = 0;
    for (size_t i = 0; i < n; ++i) {
        uint8_t c = v[i];
        if (c == '.') {
            if (!label || v[i - 1] == '-') return false;
            label = 0;
            continue;
        }
        bool alnum = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9');
        if ((!alnum && !(c == '-' && label)) || ++label > 63) return false;
    }
    if (!label || v[n - 1] == '-') return false;
    memcpy(out, v, n);
    out[n] = 0;
    return true;
}

// Called with mu held. Do not infer a choice from which proxy spoke first.
static const struct attach *wanted(const br_pdn *p) {
    if (!p->enabled || !p->radio || p->stopping || p->guest || p->release_failed) return NULL;
    if (p->slot) {
        const struct attach *a = &p->by_slot[p->slot - 1];
        return a->apn[0] ? a : NULL;
    }
    for (unsigned i = 0; i < 2; i++)
        if (p->by_slot[i].sole && p->by_slot[i].apn[0]) return &p->by_slot[i];
    return NULL;
}

static void advance(br_pdn *p) {
    p->epoch++;
    pthread_cond_broadcast(&p->changed);
}

// Wait for cancellation, optionally with a monotonic deadline. Zero only
// checks ownership. No radio command is issued while the mutex is held.
static bool cancelled(br_pdn *p, uint64_t epoch, int seconds) {
    struct timespec until;
    if (seconds > 0) {
        clock_gettime(CLOCK_MONOTONIC, &until);
        until.tv_sec += seconds;
    }
    pthread_mutex_lock(&p->mu);
    while (seconds && p->epoch == epoch) {
        int rc = seconds < 0 ? pthread_cond_wait(&p->changed, &p->mu)
                             : pthread_cond_timedwait(&p->changed, &p->mu, &until);
        if (rc) break;
    }
    bool stop = p->epoch != epoch;
    pthread_mutex_unlock(&p->mu);
    return stop;
}

static bool usable_ip(const qmi_wds_settings *s) {
    struct in_addr ip;
    return s->have_ipv4 && inet_pton(AF_INET, s->ipv4, &ip) == 1 && ip.s_addr && ip.s_addr != INADDR_NONE;
}

// Two retries at the first interval, then doubling. Never give up for the rest
// of the session: a call can fail only because there is no coverage right now.
static int retry_delay(unsigned attempt) {
    int delay = PDN_RETRY_SECONDS;
    for (unsigned i = 3; i < attempt && delay < PDN_RETRY_MAX_SECONDS; ++i) delay *= 2;
    return delay < PDN_RETRY_MAX_SECONDS ? delay : PDN_RETRY_MAX_SECONDS;
}

static int64_t seconds_now(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return now.tv_sec;
}

static void on_status(void *ctx, unsigned service, const qmi_msg *m) {
    qmi_wds_status_ind s;
    (void)service;
    // Only a hint. The modem's own answer decides below.
    if (!qmi_wds_decode_status_ind(m, &s) && (s.status == 1 || s.reconfiguration)) *(bool *)ctx = true;
}

enum call_end { CALL_CANCELLED, CALL_DROPPED, CALL_MOVED };

// Wait on a live call. The network can end it (lost coverage, a move between
// cells, an operator timeout) or give it another address, and nobody else tells
// this worker. CALL_DROPPED: the modem says there is no call left to stop.
static enum call_end watch_call(br_pdn *p, uint64_t epoch, qmi_client *c, bool *hint, const char *ip) {
    for (unsigned check = 1;; ++check) {
        if (cancelled(p, epoch, PDN_CHECK_SECONDS)) return CALL_CANCELLED;
        while (qmi_client_pump(c, 0) > 0) {}
        if (!*hint && check % PDN_QUERY_CHECKS) continue;
        uint16_t err = 0;
        int status = 0;
        // No answer proves nothing. Keep the call and the hint, and ask again.
        if (qmi_wds_get_packet_status(c, &status, &err)) continue;
        if (status == 1) return CALL_DROPPED;
        qmi_wds_settings now = {0};
        if (*hint && !qmi_wds_get_current_settings(c, &now, &err) && usable_ip(&now) && strcmp(now.ipv4, ip))
            return CALL_MOVED;
        *hint = false;
    }
}

static void host_call(br_pdn *p, uint64_t epoch, const struct attach *a) {
    int delay = 0;
    for (unsigned attempt = 1;; ++attempt) {
        if (cancelled(p, epoch, delay)) return;
        delay = retry_delay(attempt + 1);
        uint16_t err = 0;
        int rc = 0;
        qmi_transport *t = qmi_qrtr_open();
        // qmi_client_open consumes t even on failure.
        qmi_client *c = t ? qmi_client_open(t, QMI_SVC_WDS, 1000, &rc) : NULL;
        if (!c) {
            fprintf(stderr, "pdn: WDS unavailable (%d), attempt %u\n", t ? rc : -errno, attempt);
            continue;
        }
        bool hint = false;
        qmi_client_on_indication(c, on_status, &hint);
        struct br_pdn_net net = {0};
        qmi_wds_started handle = {0};
        enum call_end end = CALL_CANCELLED;
        bool started = false, up = false, setup_failed = false;
        const char *step = "bind subscription";
        if (cancelled(p, epoch, 0) || qmi_bind_subscription(c, a->sub, &err)) goto release;
        step = "bind mux";
        if (cancelled(p, epoch, 0) || qmi_wds_bind_mux_data_port(c, 4, 1, PDN_MUX_ID, &err)) goto release;
        step = "StartNetwork";
        if (cancelled(p, epoch, 0) || qmi_wds_start_network(c, 0, a->apn, 0, &handle, &err)) goto release;
        started = true;
        step = "GetCurrentSettings";
        for (unsigned i = 0; i < 30; ++i) {
            qmi_wds_settings settings = {0};
            if (cancelled(p, epoch, i ? 2 : 0)) break;
            if (qmi_wds_get_current_settings(c, &settings, &err) || !usable_ip(&settings)) continue;
            if (cancelled(p, epoch, 0)) break;
            if (br_pdn_net_apply(&net, &settings, p->scratch)) {
                setup_failed = true;
                fprintf(stderr, "pdn: rmnet setup failed (%d)\n", errno);
                break;
            }
            up = true;
            fprintf(stderr, "pdn: PDN up on %s, subscription %d\n", PDN_NETDEV, a->sub);
            int64_t since = seconds_now();
            end = watch_call(p, epoch, c, &hint, settings.ipv4);
            if (end != CALL_CANCELLED) {
                fprintf(stderr, "pdn: %s, reconnecting\n",
                        end == CALL_DROPPED ? "the network ended the call" : "the network changed the address");
                if (seconds_now() - since >= PDN_STABLE_SECONDS) {
                    attempt = 0;
                    delay = PDN_RECONNECT_SECONDS;
                }
            }
            break;
        }
    release:
        if (!up && !setup_failed && !cancelled(p, epoch, 0))
            fprintf(stderr, "pdn: %s failed (QMI 0x%04x), attempt %u\n", step, err, attempt);
        br_pdn_net_restore(&net);
        // Even cancellation between StartNetwork and GetCurrentSettings,
        // or a failed setup, must stop the exact handle on its owning client.
        bool failed = started && end != CALL_DROPPED && qmi_wds_stop_network(c, handle.handle, &err);
        if (failed) {
            // The modem also refuses to stop a call that the network has already
            // ended. The mux is free then, so only a live call blocks it.
            int status = 0;
            uint16_t ignored = 0;
            if (!qmi_wds_get_packet_status(c, &status, &ignored) && status == 1) failed = false;
        }
        qmi_client_close(c);
        if (failed) {
            fprintf(stderr, "pdn: StopNetwork failed (QMI 0x%04x), mux unavailable\n", err);
            pthread_mutex_lock(&p->mu);
            p->release_failed = true;
            pthread_mutex_unlock(&p->mu);
            return;
        }
        if (started) fprintf(stderr, "pdn: host bearer released\n");
    }
}

static void *pdn_thread(void *opaque) {
    br_pdn *p = opaque;
    pthread_mutex_lock(&p->mu);
    uint64_t done = 0;
    while (!p->stopping) {
        const struct attach *a = wanted(p);
        if (!a || done == p->epoch) {
            pthread_cond_wait(&p->changed, &p->mu);
            continue;
        }
        struct attach current = *a;
        done = p->epoch;
        p->busy = true;
        pthread_mutex_unlock(&p->mu);
        host_call(p, done, &current);
        pthread_mutex_lock(&p->mu);
        p->busy = false;
        pthread_cond_broadcast(&p->changed);
    }
    pthread_mutex_unlock(&p->mu);
    return NULL;
}

br_pdn *br_pdn_create(const char *scratch, bool radio, bool enabled, unsigned slot) {
    if (!scratch || !*scratch || slot > 2) return NULL;
    br_pdn *p = calloc(1, sizeof *p);
    if (!p) return NULL;
    p->radio = radio;
    p->enabled = enabled;
    p->slot = slot;
    p->scratch = strdup(scratch);
    if (!p->scratch || pthread_mutex_init(&p->mu, NULL)) goto fail;
    pthread_condattr_t attr;
    if (pthread_condattr_init(&attr)) goto mutex;
    int rc = pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    if (!rc) rc = pthread_cond_init(&p->changed, &attr);
    pthread_condattr_destroy(&attr);
    if (rc) goto mutex;
    if (!pthread_create(&p->worker, NULL, pdn_thread, p)) return p;
    pthread_cond_destroy(&p->changed);
mutex:
    pthread_mutex_destroy(&p->mu);
fail:
    free(p->scratch);
    free(p);
    return NULL;
}

bool br_pdn_note_attach(br_pdn *p, int sub, unsigned slot, bool sole, const uint8_t *v, size_t n) {
    struct attach a = { .sub = sub, .sole = sole };
    if (!p || sub < 0 || sub > 1 || !slot || slot > 2 || !parse_apn(v, n, a.apn)) return false;
    pthread_mutex_lock(&p->mu);
    struct attach *old = &p->by_slot[slot - 1];
    if (!p->radio || p->guest || p->stopping ||
        (old->sub == sub && old->sole == sole && !strcmp(old->apn, a.apn))) {
        pthread_mutex_unlock(&p->mu);
        return false;
    }
    const struct attach *previous = wanted(p);
    struct attach *other = &p->by_slot[2 - slot];
    if (sole || other->sub == sub) memset(other, 0, sizeof *other);
    else other->sole = false;
    *old = a;
    if (previous != wanted(p) || previous == old) advance(p);
    pthread_mutex_unlock(&p->mu);
    return true;
}

void br_pdn_configure(br_pdn *p, bool radio, bool enabled, unsigned slot) {
    if (!p || slot > 2) return;
    pthread_mutex_lock(&p->mu);
    if (p->radio != radio || p->enabled != enabled || p->slot != slot) {
        if (!radio) memset(p->by_slot, 0, sizeof p->by_slot);
        if (!radio || !enabled || slot != p->slot) br_pdn_net_restore(&p->guest_net);
        p->radio = radio;
        p->enabled = enabled;
        p->slot = slot;
        advance(p);
    }
    pthread_mutex_unlock(&p->mu);
}

bool br_pdn_guest_start(br_pdn *p) {
    if (!p) return true;
    pthread_mutex_lock(&p->mu);
    if (p->radio && p->enabled && !p->guest) {
        p->guest = true;
        advance(p);
    }
    while (p->busy) pthread_cond_wait(&p->changed, &p->mu);
    bool ok = p->guest && p->radio && p->enabled && !p->release_failed && !p->stopping;
    pthread_mutex_unlock(&p->mu);
    return ok;
}

// Only a successful guest StartNetwork on mux 8 needs the guest link.
// Never raise arbitrary rmnet interfaces in response to an IP packet.
void br_pdn_guest_link(br_pdn *p, bool up) {
    if (!p) return;
    pthread_mutex_lock(&p->mu);
    if (!up) br_pdn_net_restore(&p->guest_net);
    else if (p->guest && !p->busy && !p->release_failed && p->radio && p->enabled &&
             !p->guest_net.state && br_pdn_net_guest_up(&p->guest_net))
        fprintf(stderr, "pdn: guest link unavailable (%d)\n", errno);
    pthread_mutex_unlock(&p->mu);
}

void br_pdn_destroy(br_pdn *p) {
    if (!p) return;
    pthread_mutex_lock(&p->mu);
    p->stopping = true;
    advance(p);
    pthread_mutex_unlock(&p->mu);
    pthread_join(p->worker, NULL);
    br_pdn_net_restore(&p->guest_net);
    pthread_cond_destroy(&p->changed);
    pthread_mutex_destroy(&p->mu);
    free(p->scratch);
    free(p);
}
