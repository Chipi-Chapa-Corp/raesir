/* Native Steam control test double; never connects to the real client. */
#define CreateInterface CreateOwnershipInterface
#include "steamclient.c"
#undef CreateInterface
#include <stddef.h>

static Object engine, manager, billing;
static void *engine_table[44], *manager_table[96], *billing_table[12];
#ifdef _WIN32
/* MSVC x64 RTTI with image-relative offsets; no C++ compiler is needed. */
struct ManagerInfo {
    void *type_vtable, *spare;
    char name[32];
    uint32_t locator[6];
};
static struct ManagerInfo manager_info = {
    .name = ".?AVIClientAppManagerMap@@",
    .locator = {1, 0, 0, 0, 0, offsetof(struct ManagerInfo, locator)},
};
static struct ManagerInfo billing_info = {
    .name = ".?AVIClientBillingMap@@",
    .locator = {1, 0, 0, 0, 0, offsetof(struct ManagerInfo, locator)},
};
#define MANAGER_RTTI manager_info.locator
#define BILLING_RTTI billing_info.locator
#define SIZE_MARKER ".byte 0x41, 0xb8\n.long 0xf8\n"
#else
static struct { void *unused; const char *name; } manager_info = {0, "20IClientAppManagerMap"};
static struct { void *unused; const char *name; } billing_info = {0, "17IClientBillingMap"};
#define MANAGER_RTTI &manager_info
#define BILLING_RTTI &billing_info
#define SIZE_MARKER ".byte 0xba\n.long 0xf8\n"
#endif
static uint32_t state = 4, mutations = 0, claimed_app = 0, claimed_install_app = 0;
static const char *volatile sink_str = 0;
static volatile int never_branch = 0;
#define TAG_METHOD(iface, name) do { sink_str = iface; sink_str = name; } while (0)

static bool control_subscribed(void *self, uint32_t app) {
    return app == 42 || (claimed_app != 0 && app == claimed_app) ||
           (claimed_install_app != 0 && app == claimed_install_app);
}

static uint64_t request_free_map(void *self, const uint32_t *apps, uint32_t count) {
    TAG_METHOD("IClientBilling", "RequestFreeLicenseForApps");
    if (!apps || count != 1) abort();
    if (apps[0] == 730) { claimed_app = 730; return 101; }
    if (apps[0] == 731) { claimed_install_app = 731; return 102; }
    return 0;
}

static uint32_t install_map(void *self, uint32_t app, uint32_t folder, bool flag) {
    TAG_METHOD("IClientAppManager", "InstallApp");
    if ((app != 42 && app != 731) || folder != 0 || flag) abort();
    mutations++; state = 4; return 0;
}
static uint32_t remove_map(void *self, uint32_t app) {
    TAG_METHOD("IClientAppManager", "UninstallApp");
    if (app != 42) abort();
    mutations++; state = 1; return 0;
}
static uint32_t state_map(void *self, uint32_t app) {
    TAG_METHOD("IClientAppManager", "GetAppInstallState");
    return (app == 42 || app == 731) ? state : 1;
}
static uint32_t folder_map(void *self, uint32_t app) {
    (void)self; (void)app;
    TAG_METHOD("IClientAppManager", "GetAppLibraryFolder");
    return 0;
}
static bool update_map(void *self, uint32_t app, uint64_t *out) {
    TAG_METHOD("IClientAppManager", "GetUpdateInfo");
    if (never_branch) {
        __asm__ volatile(SIZE_MARKER);
    }
    memset(out, 0, 248); out[16] = 450; out[17] = 1000; return app == 42;
}
static bool queue_map(void *self, uint32_t app, uint32_t placement) {
    TAG_METHOD("IClientAppManager", "ChangeAppDownloadQueuePlacement");
    if (app != 42 || (placement != 1 && placement != 6)) abort();
    mutations++; state = 2 | (placement == 6 ? 512 : (256 | 1024)); return true;
}
static void *get_manager(void *self, int user, int pipe, const char *version) {
    if (pipe != 7 || user != 8 || strcmp(version, "CLIENTAPPMANAGER_INTERFACE_VERSION001")) abort();
    return &manager;
}
static void *get_billing(void *self, int user, int pipe, const char *version) {
    if (pipe != 7 || user != 8 || strcmp(version, "CLIENTBILLING_INTERFACE_VERSION001")) abort();
    return &billing;
}
void fixture_state(uint32_t value) { state = value; }
void fixture_logged_on(bool value) { online = value; }
void fixture_incompatible(void) {
#ifdef _WIN32
    manager_info.name[0] = '!';
#else
    manager_info.name = "21ChangedAppManagerMap";
#endif
}
uint32_t fixture_mutations(void) { return mutations; }
void *CreateInterface(const char *version, int *result) {
    if (strcmp(version, "CLIENTENGINE_INTERFACE_VERSION005")) {
        void *res = CreateOwnershipInterface(version, result);
        apps_table[6] = control_subscribed;
        return res;
    }
    engine_table[15] = get_billing;
    engine_table[43] = get_manager; engine.vtable = engine_table;
    manager_table[0] = MANAGER_RTTI;
#ifdef FIXTURE_SHIFTED_SLOTS
    manager_table[1] = install_map; manager_table[2] = remove_map; manager_table[6] = state_map;
    manager_table[84] = folder_map;
    manager_table[22] = update_map; manager_table[59] = queue_map;
    billing_table[0] = BILLING_RTTI;
    billing_table[8] = request_free_map;
#else
    manager_table[1] = install_map; manager_table[2] = remove_map; manager_table[5] = state_map;
    manager_table[83] = folder_map;
    manager_table[21] = update_map; manager_table[57] = queue_map;
    billing_table[0] = BILLING_RTTI;
    billing_table[7] = request_free_map;
#endif
    manager.vtable = &manager_table[1];
    billing.vtable = &billing_table[1];
    return &engine;
}
