// SPDX-License-Identifier: MIT
// Host-driven cellular data: when the guest never starts the modem's packet data
// (no guest WDS StartNetwork ever arrives), bring the PDN up from the host with the
// attach APN the modem itself reports in its WDS attach-params indication, then
// configure rmnet_data7 (UP+IPv4), install a host default route through it and
// refresh uplink.state + resolv.conf so the guest stack discovers everything through
// its existing paths (getifaddrs, uplink hint, DNS). If CommCenter ever starts its
// own data call, the host stands down; dual bearers cannot collide (different mux).
//
// One worker thread, started once on the first snooped attach APN, brings the PDN up
// at once (CommCenter never starts the call; a guest StartNetwork that arrives first
// still wins). Bounded work only (3 attempts, 60 s apart), every step a lasting verdict
// line. Teardown stops the worker, releases the modem PDN, removes the route, clears the
// address, takes the link back down and restores the uplink files, so the way back to
// One UI is untouched.
#include "pdn.h"

#include "../qmi/qmi.h"

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <net/if.h>
#include <poll.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

// The guest's pdp_ip0 unit rides rmnet_data7 (DATA_MUX_BASE): bind the same mux so
// the host bearer lands on that link. QMI endpoint: embedded, interface 1.
#define PDN_NETDEV "rmnet_data7"
#define PDN_MUX_ID 8
#define PDN_EP_TYPE 4u
#define PDN_EP_IFACE 1u
#define PDN_RETRY_S 60
#define PDN_ATTEMPTS 3
#define PDN_QMI_WAIT_MS 8000
#define PDN_RT_TABLE_MAIN 254
#define PDN_SCRATCH "/data/data/ikernel-scratch"

static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_wake = PTHREAD_COND_INITIALIZER;
static pthread_t g_thr;
static bool g_started;
static bool g_stop;
static bool g_guest_started;
static char g_apn[64];
static uint32_t g_handle;
static bool g_have_handle;
static bool g_route_added;
static bool g_rule_added;
static bool g_addr_set;
static qmi_client *g_qc;    // WDS client kept open while the bearer is up (closes its own transport)

// Uplink-file backups (session-scoped files; restored on teardown).
static char g_uplink_back[65536];
static size_t g_uplink_back_len;
static bool g_have_uplink_back;
static char g_resolv_back[65536];
static size_t g_resolv_back_len;
static bool g_have_resolv_back;

static void note(const char *fmt, ...) {
    char line[256];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    fprintf(stderr, "pdn: %s\n", line);
    fflush(stderr);
}

static bool interrupted(void) {
    bool s;
    pthread_mutex_lock(&g_mu);
    s = g_stop;
    pthread_mutex_unlock(&g_mu);
    return s;
}

// Interruptible sleep (seconds). Returns true when asked to stop.
static bool sleep_interruptible(long seconds) {
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    until.tv_sec += seconds;
    pthread_mutex_lock(&g_mu);
    while (!g_stop) {
        if (pthread_cond_timedwait(&g_wake, &g_mu, &until) == ETIMEDOUT) break;
    }
    bool s = g_stop;
    pthread_mutex_unlock(&g_mu);
    return s;
}

static bool valid_apn_char(char c) {
    return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '-';
}

// First dotted hostname-like run inside a TLV value (robust to leading bytes).
static bool sniff_apn(const uint8_t *v, size_t n, char *out, size_t size) {
    for (size_t i = 0; i < n; i++) {
        size_t j = i;
        bool dot = false;
        while (j < n && j - i < size && valid_apn_char((char)v[j])) {
            if (v[j] == '.') dot = true;
            j++;
        }
        if (dot && j - i >= 3 && j - i < size) {
            memcpy(out, v + i, j - i);
            out[j - i] = 0;
            return true;
        }
        if (j > i) i = j;
    }
    return false;
}

static bool has_ipv4(const char *s) {
    struct in_addr a;
    return s[0] != 0 && inet_pton(AF_INET, s, &a) == 1 && a.s_addr != 0 && a.s_addr != 0xffffffffu;
}

// Merge cell_* keys (plus primary=) into an uplink.state text, preserving the rest.
// Returns a malloc'd buffer (or NULL).
static char *merge_uplink(const char *orig, const char *ip, const char *mask, const char *gw, const char *mtu) {
    const char *drop[] = { "cell_ip=", "cell_mask=", "cell_gateway=", "cell_mtu=", "primary=" };
    size_t cap = (orig ? strlen(orig) : 0) + 256, len = 0;
    char *out = malloc(cap + 1);
    if (!out) return NULL;
    if (orig) {
        const char *p = orig;
        while (*p) {
            const char *eol = strchr(p, '\n');
            size_t n = eol ? (size_t)(eol - p) : strlen(p);
            bool keep = true;
            for (unsigned k = 0; k < sizeof drop / sizeof *drop; k++) {
                size_t kl = strlen(drop[k]);
                if (n >= kl && !memcmp(p, drop[k], kl)) { keep = false; break; }
            }
            if (keep) {
                if (len + n + 1 > cap) { free(out); return NULL; }
                memcpy(out + len, p, n);
                len += n;
                out[len++] = '\n';
            }
            p = eol ? eol + 1 : p + n;
        }
    }
    int w = snprintf(out + len, cap - len + 1, "cell_ip=%s\ncell_mask=%s\ncell_gateway=%s\ncell_mtu=%s\nprimary=%s\n",
                     ip, mask[0] ? mask : "255.255.255.255", gw[0] ? gw : ip, mtu[0] ? mtu : "1500", PDN_NETDEV);
    if (w < 0 || (size_t)w > cap - len) { free(out); return NULL; }
    return out;
}

static int write_file(const char *path, const char *data) {
    char tmp[300];
    if (snprintf(tmp, sizeof tmp, "%s.new", path) >= (int)sizeof tmp) return -1;
    FILE *f = fopen(tmp, "wb");
    if (!f) return -1;
    size_t n = strlen(data), w = fwrite(data, 1, n, f);
    int rc = fclose(f);
    if (w != n || rc) { unlink(tmp); return -1; }
    if (rename(tmp, path)) { unlink(tmp); return -1; }
    return 0;
}

static char *read_file(const char *path, size_t max) {
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    char *buf = malloc(max + 1);
    if (!buf) { fclose(f); return NULL; }
    size_t n = fread(buf, 1, max, f);
    fclose(f);
    buf[n] = 0;
    return buf;
}

// ---- rmnet link config (ioctl; the bridge's celldata only ever flips IFF_UP) ----

static int cloexec_socket(int domain, int type, int protocol) {
    int fd = socket(domain, type, protocol);
    if (fd >= 0) {
        int flags = fcntl(fd, F_GETFD);
        if (flags >= 0) fcntl(fd, F_SETFD, flags | FD_CLOEXEC);
    }
    return fd;
}

static int netdev_ifindex(void) {
    unsigned idx = if_nametoindex(PDN_NETDEV);
    if (!idx) note("rmnet %s missing", PDN_NETDEV);
    return (int)idx;
}

static int netdev_set_addr(const char *ip, const char *mask, const char *mtu) {
    int fd = cloexec_socket(AF_INET, SOCK_DGRAM, 0);
    if (fd < 0) { note("socket failed (%d)", errno); return -1; }
    struct ifreq ifr;
    memset(&ifr, 0, sizeof ifr);
    snprintf(ifr.ifr_name, sizeof ifr.ifr_name, "%s", PDN_NETDEV);
    struct sockaddr_in *sin = (struct sockaddr_in *)&ifr.ifr_addr;
    sin->sin_family = AF_INET;
    if (inet_pton(AF_INET, ip, &sin->sin_addr) != 1) { close(fd); return -1; }
    if (ioctl(fd, SIOCSIFADDR, &ifr)) { note("SIOCSIFADDR %s=%s failed (%d)", PDN_NETDEV, ip, errno); close(fd); return -1; }
    if (mask[0] && inet_pton(AF_INET, mask, &sin->sin_addr) == 1) {
        if (ioctl(fd, SIOCSIFNETMASK, &ifr)) note("SIOCSIFNETMASK failed (%d), continuing", errno);
    }
    if (mtu[0]) {
        ifr.ifr_mtu = atoi(mtu);
        if (ifr.ifr_mtu >= 576 && ifr.ifr_mtu <= 9000 && ioctl(fd, SIOCSIFMTU, &ifr))
            note("SIOCSIFMTU failed (%d), continuing", errno);
    }
    if (ioctl(fd, SIOCGIFFLAGS, &ifr)) { close(fd); return -1; }
    if (!(ifr.ifr_flags & IFF_UP)) {
        ifr.ifr_flags |= IFF_UP;
        if (ioctl(fd, SIOCSIFFLAGS, &ifr)) { note("bringing %s UP failed (%d)", PDN_NETDEV, errno); close(fd); return -1; }
    }
    close(fd);
    return 0;
}

static void netdev_clear(void) {
    int fd = cloexec_socket(AF_INET, SOCK_DGRAM, 0);
    if (fd < 0) return;
    struct ifreq ifr;
    memset(&ifr, 0, sizeof ifr);
    snprintf(ifr.ifr_name, sizeof ifr.ifr_name, "%s", PDN_NETDEV);
    struct sockaddr_in *sin = (struct sockaddr_in *)&ifr.ifr_addr;
    sin->sin_family = AF_INET;
    sin->sin_addr.s_addr = 0;
    ioctl(fd, SIOCSIFADDR, &ifr);
    if (!ioctl(fd, SIOCGIFFLAGS, &ifr) && (ifr.ifr_flags & IFF_UP)) {
        ifr.ifr_flags &= (short)~IFF_UP;
        ioctl(fd, SIOCSIFFLAGS, &ifr);
    }
    close(fd);
}

// ---- minimal netlink: default route via rm0net link (host DNS needs it) ----
// Hand-rolled wire structs (stable ABI; avoids NDK header variance).

#define PDN_AF_NETLINK 16u
#define PDN_NETLINK_ROUTE 0u
#define PDN_NLMSG_HDRLEN 16u
#define PDN_RTM_NEWROUTE 24u
#define PDN_RTM_DELROUTE 25u
#define PDN_RTM_NEWRULE 32u
#define PDN_RTM_DELRULE 33u
#define PDN_NLM_F_REQUEST 1u
#define PDN_NLM_F_ACK 4u
#define PDN_NLM_F_CREATE 0x400u
#define PDN_NLM_F_EXCL 0x200u
#define PDN_NLMSG_ERROR 2u
#define PDN_RTA_OIF 4u
#define PDN_FRA_PRIORITY 6u
#define PDN_RTPROT_BOOT 3u
#define PDN_RT_SCOPE_UNIVERSE 0u
#define PDN_RTN_UNICAST 1u
#define PDN_FR_ACT_TO_TBL 1u
#define PDN_RULE_PREF 30500u        // before Android's 32000 unreachable, after its marked rules

struct pdn_nlmsg {
    uint32_t len;
    uint16_t type, flags;
    uint32_t seq, pid;
};

struct pdn_rtmsg {
    uint8_t family, dst_len, src_len, tos, table, protocol, scope, type;
    uint32_t flags;
};

struct pdn_fib_rule {
    uint8_t family, dst_len, src_len, tos, table, res1, res2, action;
    uint32_t flags;
};

struct pdn_rtattr {
    uint16_t len, type;
};

struct pdn_nladdr {
    uint16_t family, pad;
    uint32_t pid, groups;
};
_Static_assert(sizeof(struct pdn_nlmsg) == 16, "nlmsghdr ABI");
_Static_assert(sizeof(struct pdn_rtmsg) == 12, "rtmsg ABI");
_Static_assert(sizeof(struct pdn_fib_rule) == 12, "fib_rule_hdr ABI");

static int netlink_route(bool add, unsigned ifindex) {
    int fd = cloexec_socket(PDN_AF_NETLINK, SOCK_RAW, PDN_NETLINK_ROUTE);
    if (fd < 0) return -1;
    struct pdn_nladdr local = { PDN_AF_NETLINK, 0, 0, 0 };   // 0: kernel assigns a unique port id
    if (bind(fd, (struct sockaddr *)&local, sizeof local)) { close(fd); return -1; }
    uint8_t req[64];
    memset(req, 0, sizeof req);
    struct pdn_nlmsg *h = (struct pdn_nlmsg *)req;
    h->len = PDN_NLMSG_HDRLEN + 12 + 8;
    h->type = add ? PDN_RTM_NEWROUTE : PDN_RTM_DELROUTE;
    h->flags = PDN_NLM_F_REQUEST | PDN_NLM_F_ACK | (add ? PDN_NLM_F_CREATE | PDN_NLM_F_EXCL : 0);
    h->seq = add ? 0x70646e31u : 0x70646e32u;
    h->pid = 0;
    struct pdn_rtmsg *r = (struct pdn_rtmsg *)(req + PDN_NLMSG_HDRLEN);
    r->family = AF_INET;
    r->table = PDN_RT_TABLE_MAIN;
    r->protocol = PDN_RTPROT_BOOT;
    r->scope = PDN_RT_SCOPE_UNIVERSE;
    r->type = PDN_RTN_UNICAST;
    struct pdn_rtattr *a = (struct pdn_rtattr *)(req + PDN_NLMSG_HDRLEN + 12);
    a->len = 8;
    a->type = PDN_RTA_OIF;
    memcpy(req + PDN_NLMSG_HDRLEN + 12 + 4, &ifindex, 4);
    struct pdn_nladdr kern = { PDN_AF_NETLINK, 0, 0, 0 };
    if (sendto(fd, req, h->len, 0, (struct sockaddr *)&kern, sizeof kern) < 0) { close(fd); return -1; }
    struct pollfd pfd = { .fd = fd, .events = POLLIN };
    if (poll(&pfd, 1, 3000) <= 0) { close(fd); return -1; }
    uint8_t ans[128];
    ssize_t n = recv(fd, ans, sizeof ans, 0);
    close(fd);
    if (n < (ssize_t)(PDN_NLMSG_HDRLEN + 4)) return -1;
    struct pdn_nlmsg *ah = (struct pdn_nlmsg *)ans;
    if (ah->type != PDN_NLMSG_ERROR) return -1;
    int err = *(int *)(ans + PDN_NLMSG_HDRLEN);
    if (err == 0 || (add && err == -EEXIST) || (!add && err == -ESRCH)) return 0;
    errno = -err;
    return -1;
}

// Android's policy rules end in "32000: from all unreachable" and have no main-table
// rule, so an unmarked socket (host DNS, ikernel's resolver) never reaches the main
// default route. Add one rule before 32000 that looks up main; removed on teardown.
static int netlink_rule(bool add) {
    int fd = cloexec_socket(PDN_AF_NETLINK, SOCK_RAW, PDN_NETLINK_ROUTE);
    if (fd < 0) return -1;
    struct pdn_nladdr local = { PDN_AF_NETLINK, 0, 0, 0 };
    if (bind(fd, (struct sockaddr *)&local, sizeof local)) { close(fd); return -1; }
    uint8_t req[64];
    memset(req, 0, sizeof req);
    struct pdn_nlmsg *h = (struct pdn_nlmsg *)req;
    h->len = PDN_NLMSG_HDRLEN + 12 + 8;
    h->type = add ? PDN_RTM_NEWRULE : PDN_RTM_DELRULE;
    h->flags = PDN_NLM_F_REQUEST | PDN_NLM_F_ACK | (add ? PDN_NLM_F_CREATE | PDN_NLM_F_EXCL : 0);
    h->seq = add ? 0x70646e41u : 0x70646e42u;
    struct pdn_fib_rule *r = (struct pdn_fib_rule *)(req + PDN_NLMSG_HDRLEN);
    r->family = AF_INET;
    r->table = PDN_RT_TABLE_MAIN;
    r->action = PDN_FR_ACT_TO_TBL;
    struct pdn_rtattr *a = (struct pdn_rtattr *)(req + PDN_NLMSG_HDRLEN + 12);
    uint32_t pref = PDN_RULE_PREF;
    a->len = 8;
    a->type = PDN_FRA_PRIORITY;
    memcpy(req + PDN_NLMSG_HDRLEN + 12 + 4, &pref, 4);
    struct pdn_nladdr kern = { PDN_AF_NETLINK, 0, 0, 0 };
    if (sendto(fd, req, h->len, 0, (struct sockaddr *)&kern, sizeof kern) < 0) { close(fd); return -1; }
    struct pollfd pfd = { .fd = fd, .events = POLLIN };
    if (poll(&pfd, 1, 3000) <= 0) { close(fd); return -1; }
    uint8_t ans[128];
    ssize_t n = recv(fd, ans, sizeof ans, 0);
    close(fd);
    if (n < (ssize_t)(PDN_NLMSG_HDRLEN + 4)) return -1;
    struct pdn_nlmsg *ah = (struct pdn_nlmsg *)ans;
    if (ah->type != PDN_NLMSG_ERROR) return -1;
    int err = *(int *)(ans + PDN_NLMSG_HDRLEN);
    if (err == 0 || (add && err == -EEXIST) || (!add && (err == -ENOENT || err == -ESRCH))) return 0;
    errno = -err;
    return -1;
}

// ---- the worker ----

static void *pdn_thread(void *arg) {
    (void)arg;
    bool guest = false;
    pthread_mutex_lock(&g_mu);
    guest = g_guest_started;
    pthread_mutex_unlock(&g_mu);
    if (guest) { note("guest started its own data call, standing down"); return NULL; }

    char apn[64];
    pthread_mutex_lock(&g_mu);
    snprintf(apn, sizeof apn, "%s", g_apn);
    pthread_mutex_unlock(&g_mu);

    qmi_transport *t = NULL;
    qmi_client *qc = NULL;
    char ip[16] = "", mask[16] = "", gw[16] = "", dns1[16] = "", dns2[16] = "", mtu[16] = "";
    for (int attempt = 0; attempt < PDN_ATTEMPTS; attempt++) {
        if (attempt && sleep_interruptible(PDN_RETRY_S)) goto out;
        if (interrupted()) goto out;
        t = qmi_qrtr_open();
        if (!t) { note("QRTR open failed (%d), attempt %d", errno, attempt + 1); continue; }
        int err = 0;
        qc = qmi_client_open(t, QMI_SVC_WDS, PDN_QMI_WAIT_MS, &err);
        if (!qc) {
            note("WDS client open failed (%d), attempt %d", err, attempt + 1);
            t = NULL;          // qmi_client_open took ownership and closed the transport
            continue;
        }
        uint16_t qerr = 0;
        if (qmi_bind_subscription(qc, 0, &qerr)) note("WDS bind primary failed (0x%04x), continuing", qerr);
        if (qmi_wds_bind_mux_data_port(qc, PDN_EP_TYPE, PDN_EP_IFACE, PDN_MUX_ID, &qerr)) {
            note("WDS bind mux %d failed (0x%04x), attempt %d", PDN_MUX_ID, qerr, attempt + 1);
            goto next_attempt;
        }
        qmi_wds_started st;
        memset(&st, 0, sizeof st);
        if (qmi_wds_start_network(qc, 0, apn, 4, &st, &qerr)) {
            note("WDS StartNetwork %s failed (0x%04x), attempt %d", apn, qerr, attempt + 1);
            goto next_attempt;
        }
        pthread_mutex_lock(&g_mu);
        g_handle = st.handle;
        g_have_handle = true;
        pthread_mutex_unlock(&g_mu);
        note("WDS StartNetwork %s ok (packet handle %u), waiting for the bearer", apn, st.handle);
        for (int i = 0; i < 30; i++) {
            qmi_wds_settings s;
            memset(&s, 0, sizeof s);
            if (!qmi_wds_get_current_settings(qc, &s, &qerr) && s.have_ipv4 && has_ipv4(s.ipv4)) {
                snprintf(ip, sizeof ip, "%s", s.ipv4);
                snprintf(mask, sizeof mask, "%s", s.mask[0] ? s.mask : "255.255.255.255");
                snprintf(gw, sizeof gw, "%s", s.gateway);
                snprintf(dns1, sizeof dns1, "%s", s.dns1);
                snprintf(dns2, sizeof dns2, "%s", s.dns2);
                if (s.mtu >= 576 && s.mtu <= 9000) snprintf(mtu, sizeof mtu, "%u", s.mtu);
                break;
            }
            if (sleep_interruptible(2)) goto out;
        }
        if (!ip[0]) { note("bearer has no IPv4 address, attempt %d", attempt + 1); goto next_attempt; }
        break;
    next_attempt:
        // qmi_client_close closes and frees the transport it owns; never close t twice.
        if (qc) { qmi_client_close(qc); qc = NULL; t = NULL; }
        else if (t) { t->close(t); t = NULL; }
        pthread_mutex_lock(&g_mu);
        g_have_handle = false;
        pthread_mutex_unlock(&g_mu);
    }
    if (!ip[0]) { note("no bearer after %d attempts, giving up (APN %s)", PDN_ATTEMPTS, apn); goto out; }
    if (interrupted()) goto out;

    if (netdev_set_addr(ip, mask, mtu)) { note("rmnet config failed, giving up"); goto out; }
    int ifindex = netdev_ifindex();
    if (ifindex > 0 && netlink_route(true, (unsigned)ifindex))
        note("default route via %s failed (%d), continuing without host route", PDN_NETDEV, errno);
    else if (ifindex > 0) {
        pthread_mutex_lock(&g_mu);
        g_route_added = true;
        pthread_mutex_unlock(&g_mu);
    }
    if (netlink_rule(true)) {
        note("policy rule pref %u lookup main failed (%d), host DNS unreachable", PDN_RULE_PREF, errno);
    } else {
        pthread_mutex_lock(&g_mu);
        g_rule_added = true;
        pthread_mutex_unlock(&g_mu);
    }
    {
        char uplink_path[256], resolv_path[256];
        snprintf(uplink_path, sizeof uplink_path, "%s/uplink.state", PDN_SCRATCH);
        snprintf(resolv_path, sizeof resolv_path, "%s/resolv.conf", PDN_SCRATCH);
        char *orig = read_file(uplink_path, sizeof g_uplink_back - 1);
        if (orig) {
            size_t n = strlen(orig);
            if (n < sizeof g_uplink_back) {
                memcpy(g_uplink_back, orig, n + 1);
                g_uplink_back_len = n;
                g_have_uplink_back = true;
            }
            char *merged = merge_uplink(orig, ip, mask, gw, mtu);
            free(orig);
            if (merged) {
                if (write_file(uplink_path, merged)) note("uplink.state write failed");
                free(merged);
            }
        }
        char *rorig = read_file(resolv_path, sizeof g_resolv_back - 1);
        if (rorig) {
            size_t n = strlen(rorig);
            if (n < sizeof g_resolv_back) {
                memcpy(g_resolv_back, rorig, n + 1);
                g_resolv_back_len = n;
                g_have_resolv_back = true;
            }
            free(rorig);
        }
        char dns[160];
        int n = snprintf(dns, sizeof dns, "# oneios cellular pdn %s\nnameserver %s\n%s%s%s", apn,
                         dns1[0] ? dns1 : "8.8.8.8", dns2[0] ? "nameserver " : "", dns2[0] ? dns2 : "", dns2[0] ? "\n" : "");
        if (n > 0 && write_file(resolv_path, dns)) note("resolv.conf write failed");
    }
    pthread_mutex_lock(&g_mu);
    g_addr_set = true;
    g_qc = qc;
    qc = NULL;
    t = NULL;                    // the transport is owned by g_qc
    pthread_mutex_unlock(&g_mu);
    note("PDN up: APN %s ip %s mask %s gw %s dns %s%s%s mtu %s (%s)", apn, ip, mask[0] ? mask : "-",
         gw[0] ? gw : "-", dns1[0] ? dns1 : "-", dns2[0] ? "," : "", dns2[0] ? dns2 : "", mtu[0] ? mtu : "-", PDN_NETDEV);

out:
    if (qc) qmi_client_close(qc);       // also closes and frees the owned transport
    else if (t) t->close(t);
    return NULL;
}

// ---- public API: attach snoop (proxy's WDS attach-params indication) and teardown ----

int br_pdn_note_attach(const uint8_t *sdu, size_t len) {
    char apn[64] = { 0 };
    if (!sniff_apn(sdu, len, apn, sizeof apn)) return 0;
    pthread_mutex_lock(&g_mu);
    if (g_started || g_stop) { pthread_mutex_unlock(&g_mu); return 0; }
    snprintf(g_apn, sizeof g_apn, "%s", apn);
    g_started = true;
    pthread_mutex_unlock(&g_mu);
    note("attach APN snooped: %s (bringing the PDN up if the guest stays silent)", apn);
    pthread_t thr;
    pthread_attr_t at;
    pthread_attr_init(&at);
    if (pthread_create(&thr, &at, pdn_thread, NULL)) {
        note("worker start failed (%d)", errno);
        pthread_mutex_lock(&g_mu);
        g_started = false;
        pthread_mutex_unlock(&g_mu);
        pthread_attr_destroy(&at);
        return 0;
    }
    pthread_attr_destroy(&at);
    pthread_mutex_lock(&g_mu);
    g_thr = thr;
    pthread_mutex_unlock(&g_mu);
    return 1;
}

void br_pdn_note_guest_start(void) {
    pthread_mutex_lock(&g_mu);
    g_guest_started = true;
    pthread_cond_broadcast(&g_wake);
    pthread_mutex_unlock(&g_mu);
}

void br_pdn_destroy(void) {
    pthread_mutex_lock(&g_mu);
    if (!g_started) { pthread_mutex_unlock(&g_mu); return; }
    g_stop = true;
    pthread_cond_broadcast(&g_wake);
    pthread_mutex_unlock(&g_mu);
    pthread_join(g_thr, NULL);
    // Best-effort teardown: release the modem PDN, remove the route, clear the
    // address, take the link back down and restore the uplink files.
    uint32_t handle = 0;
    bool have = false;
    qmi_client *live = NULL;
    pthread_mutex_lock(&g_mu);
    live = g_qc;
    g_qc = NULL;
    have = g_have_handle;
    handle = g_handle;
    pthread_mutex_unlock(&g_mu);
    if (!live && have) {
        // The worker was interrupted after StartNetwork and closed its client:
        // open a fresh one just to stop the bearer by its packet handle.
        qmi_transport *t = qmi_qrtr_open();
        if (t) {
            int err = 0;
            live = qmi_client_open(t, QMI_SVC_WDS, 3000, &err);   // consumes t on failure too
        }
    }
    if (live) {
        if (have) {
            uint16_t qerr = 0;
            if (qmi_wds_stop_network(live, handle, &qerr)) note("StopNetwork failed (0x%04x)", qerr);
        }
        qmi_client_close(live);
    }
    int idx = netdev_ifindex();
    if (idx > 0) {
        pthread_mutex_lock(&g_mu);
        bool route = g_route_added, addr = g_addr_set, rule = g_rule_added;
        pthread_mutex_unlock(&g_mu);
        if (rule && netlink_rule(false)) note("policy rule removal failed");
        if (route && netlink_route(false, (unsigned)idx)) note("route removal failed");
        if (addr) netdev_clear();
    }
    {
        char uplink_path[256], resolv_path[256];
        snprintf(uplink_path, sizeof uplink_path, "%s/uplink.state", PDN_SCRATCH);
        snprintf(resolv_path, sizeof resolv_path, "%s/resolv.conf", PDN_SCRATCH);
        if (g_have_uplink_back) write_file(uplink_path, g_uplink_back);
        if (g_have_resolv_back) write_file(resolv_path, g_resolv_back);
    }
    pthread_mutex_lock(&g_mu);
    g_started = false;
    g_stop = false;
    g_guest_started = false;
    g_have_handle = false;
    g_route_added = false;
    g_rule_added = false;
    g_addr_set = false;
    g_have_uplink_back = false;
    g_have_resolv_back = false;
    pthread_mutex_unlock(&g_mu);
    note("worker stopped");
}
