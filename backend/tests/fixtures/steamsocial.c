/* Native Steam social test double; never connects to the real client. */
#define CreateInterface CreateOwnershipInterface
#include "steamclient.c"
#undef CreateInterface
#include <stddef.h>
#include <stdio.h>
#ifdef _WIN32
#define SOCIAL_EXPORT __declspec(dllexport)
#else
#define SOCIAL_EXPORT __attribute__((visibility("default")))
#endif

typedef struct {
    uint64_t game_id;
    uint32_t game_ip;
    uint16_t game_port;
    uint16_t query_port;
    uint64_t lobby_id;
} FriendGameInfoRaw;

typedef struct {
    int32_t h_steam_user;
    int32_t i_callback;
    const uint8_t *pub_param;
    int32_t cub_param;
} CallbackMsg;

static Object s_friends, s_utils, s_unified, s_engine, s_cfriends, s_cmatch;
static void *friends_table[80], *utils_table[16], *unified_table[8], *engine_table[48], *cfriends_table[260], *cmatch_table[32];

#ifdef _WIN32
struct SocialRtti {
    void *type_vtable, *spare;
    char name[32];
    uint32_t locator[6];
};
static struct SocialRtti cfriends_info = {
    .name = ".?AVIClientFriendsMap@@",
    .locator = {1, 0, 0, 0, 0, offsetof(struct SocialRtti, locator)},
};
static struct SocialRtti cmatch_info = {
    .name = ".?AVIClientMatchmakingMap@@",
    .locator = {1, 0, 0, 0, 0, offsetof(struct SocialRtti, locator)},
};
#define CFRIENDS_RTTI cfriends_info.locator
#define CMATCH_RTTI cmatch_info.locator
#else
static struct { void *unused; const char *name; } cfriends_info = {0, "17IClientFriendsMap"};
static struct { void *unused; const char *name; } cmatch_info = {0, "21IClientMatchmakingMap"};
#define CFRIENDS_RTTI &cfriends_info
#define CMATCH_RTTI &cmatch_info
#endif

static int32_t self_state = 1;
static bool listen_enabled = false;
static char last_sent[256] = {0};
static uint64_t last_notified_lobby = 0;
static uint64_t last_invited_lobby = 0;
static int cb_sent = 0;

static const char *f_persona_name(void *self) { (void)self; return "FixtureSelf"; }
static int32_t f_persona_state(void *self) { (void)self; return self_state; }
static int32_t f_friend_count(void *self, int32_t flags) { (void)self; (void)flags; return 2; }

#ifdef _WIN32
static uint64_t *f_friend_by_index(void *self, uint64_t *out, int32_t idx, int32_t flags) {
    (void)self; (void)flags;
    *out = idx == 0 ? 76561198000000001ULL : 76561198000000002ULL;
    return out;
}
#else
static uint64_t f_friend_by_index(void *self, int32_t idx, int32_t flags) {
    (void)self; (void)flags;
    return idx == 0 ? 76561198000000001ULL : 76561198000000002ULL;
}
#endif

static int32_t f_friend_state(void *self, uint64_t id) {
    (void)self;
    if (id == 76561198000000000ULL) return self_state;
    return id == 76561198000000001ULL ? 1 : 0;
}
static const char *f_friend_name(void *self, uint64_t id) {
    (void)self;
    return id == 76561198000000001ULL ? "Alice" : "Bob";
}
static const char *f_player_nickname(void *self, uint64_t id) { (void)self; (void)id; return ""; }
static bool f_friend_game(void *self, uint64_t id, FriendGameInfoRaw *out) {
    (void)self;
    if (id == 76561198000000001ULL) {
        out->game_id = 730;
        out->game_ip = 0;
        out->game_port = 0;
        out->query_port = 0;
        out->lobby_id = 109775241000123456ULL;
        return true;
    }
    return false;
}
static int32_t f_avatar(void *self, uint64_t id) { (void)self; return id == 76561198000000000ULL ? 7 : 8; }
static bool f_set_listen(void *self, bool on) { (void)self; listen_enabled = on; return true; }
static bool f_reply(void *self, uint64_t id, const char *msg) {
    (void)self; (void)id;
    snprintf(last_sent, sizeof(last_sent), "%s", msg ? msg : "");
    return true;
}
static int32_t f_get_friend_msg(void *self, uint64_t id, int32_t mid, void *buf, int32_t len, int32_t *etype) {
    (void)self; (void)id; (void)mid;
    const char *txt = "gg wp";
    int n = (int)strlen(txt) + 1;
    if (n > len) n = len;
    memcpy(buf, txt, (size_t)n);
    if (etype) *etype = 1;
    return n;
}

static bool u_image_size(void *self, int32_t handle, uint32_t *w, uint32_t *h) {
    (void)self;
    if (handle <= 0) return false;
    *w = 2; *h = 2;
    return true;
}
static bool u_image_rgba(void *self, int32_t handle, uint8_t *buf, int32_t size) {
    (void)self;
    if (handle <= 0 || size < 16) return false;
    memset(buf, 0xaa, 16);
    return true;
}

static const char *volatile sink_str = 0;
#define TAG_METHOD(iface, name) do { sink_str = iface; sink_str = name; } while (0)

static void cf_set_persona_state(void *self, int32_t st) { (void)self; TAG_METHOD("IClientFriends", "SetPersonaState"); self_state = st; }
static const char *cf_extra_info(void *self, uint64_t id) { (void)self; (void)id; TAG_METHOD("IClientFriends", "GetFriendGamePlayedExtraInfo"); return ""; }
static int32_t cf_chat_count(void *self, uint64_t id) { (void)self; (void)id; TAG_METHOD("IClientFriends", "GetChatMessagesCount"); return 0; }
static int32_t cf_chat_msg(void *self, uint64_t id, int32_t idx, void *buf, int32_t cub, int32_t *et, uint64_t *ch, uint32_t *tm) {
    (void)self; (void)id; (void)idx; (void)buf; (void)cub; (void)et; (void)ch; (void)tm;
    TAG_METHOD("IClientFriends", "GetChatMessage");
    return 0;
}
static bool cf_send_msg(void *self, uint64_t id, int32_t et, const char *msg) {
    (void)self; (void)id; (void)et;
    TAG_METHOD("IClientFriends", "SendMsgToFriend");
    snprintf(last_sent, sizeof(last_sent), "%s", msg ? msg : "");
    return true;
}
static const char *cf_rp_get(void *self, uint32_t app, uint64_t id, const char *key) {
    (void)self; (void)app; (void)id;
    TAG_METHOD("IClientFriends", "GetFriendRichPresence");
    if (key && strcmp(key, "status") == 0) return "Competitive";
    return "";
}
static int32_t cf_rp_count(void *self, uint32_t app, uint64_t id) {
    (void)self; (void)app;
    TAG_METHOD("IClientFriends", "GetFriendRichPresenceKeyCount");
    return id == 76561198000000001ULL ? 1 : 0;
}
static const char *cf_rp_key(void *self, uint32_t app, uint64_t id, int32_t idx) {
    (void)self; (void)app; (void)id; (void)idx;
    TAG_METHOD("IClientFriends", "GetFriendRichPresenceKeyByIndex");
    return "status";
}
static void cf_rp_req(void *self, uint32_t app, uint64_t id) { (void)self; (void)app; (void)id; TAG_METHOD("IClientFriends", "RequestFriendRichPresence"); }
static void cf_notify_server(void *self, const char *srv, const char *pwd) { (void)self; (void)srv; (void)pwd; TAG_METHOD("IClientFriends", "NotifyGameServerChangeRequested"); }
static bool cf_notify_lobby(void *self, uint32_t app, uint64_t lobby, uint64_t fid) {
    (void)self; (void)app; (void)fid;
    TAG_METHOD("IClientFriends", "NotifyLobbyJoinRequested");
    last_notified_lobby = lobby;
    return true;
}
static bool cf_notify_rp(void *self, uint32_t app, uint64_t fid, const char *conn) {
    (void)self; (void)app; (void)fid; (void)conn;
    TAG_METHOD("IClientFriends", "NotifyRichPresenceJoinRequested");
    return true;
}
static bool cf_invite_game(void *self, uint32_t app, uint64_t fid, const char *conn) {
    (void)self; (void)app; (void)fid; (void)conn;
    TAG_METHOD("IClientFriends", "InviteUserToGame");
    return true;
}
static int32_t cf_off_cnt(void *self) { (void)self; TAG_METHOD("IClientFriends", "GetCountFriendsWithOfflineMessages"); return 0; }
static uint32_t cf_off_friend(void *self, int32_t idx) { (void)self; (void)idx; TAG_METHOD("IClientFriends", "GetFriendWithOfflineMessage"); return 0; }
static void cf_off_clear(void *self, uint32_t acc) { (void)self; (void)acc; TAG_METHOD("IClientFriends", "ClearFriendHasOfflineMessage"); }

static bool cm_invite_lobby(void *self, uint64_t lobby, uint64_t fid) {
    (void)self; (void)fid;
    TAG_METHOD("IClientMatchmaking", "InviteUserToLobby");
    last_invited_lobby = lobby;
    return true;
}

static uint64_t next_um_handle = 1;
static struct {
    uint64_t handle;
    uint64_t context;
    uint8_t payload[256];
    uint32_t size;
    bool ready;
} um_queue[8];
static int um_queue_len = 0;

static uint64_t um_send_method(void *self, const char *method, const void *req, uint32_t req_len, uint64_t ctx) {
    (void)self; (void)req; (void)req_len;
    if (!method || um_queue_len >= 8) return 0;
    uint64_t h = next_um_handle++;
    int idx = um_queue_len++;
    um_queue[idx].handle = h;
    um_queue[idx].context = ctx;
    um_queue[idx].ready = true;
    if (strcmp(method, "FriendMessages.GetRecentMessages#1") == 0) {
        /* FriendMessage { accountid=39734273 (76561198000000001), timestamp=1700000100, message="hello from steam" } */
        static const uint8_t resp[] = {
            0x0a, 0x1d,
            0x08, 0x81, 0x80, 0xf9, 0x12,
            0x10, 0x94, 0xc3, 0xd8, 0xaa, 0x06,
            0x1a, 0x10, 'h','e','l','l','o',' ','f','r','o','m',' ','s','t','e','a','m'
        };
        memcpy(um_queue[idx].payload, resp, sizeof(resp));
        um_queue[idx].size = (uint32_t)sizeof(resp);
    } else if (strcmp(method, "FriendMessages.GetActiveMessageSessions#1") == 0) {
        /* FriendMessageSession { accountid_friend=39734273, last_message=1700000100, unread=2 } */
        static const uint8_t resp[] = {
            0x0a, 0x0d,
            0x08, 0x81, 0x80, 0xf9, 0x12,
            0x10, 0x94, 0xc3, 0xd8, 0xaa, 0x06,
            0x20, 0x02
        };
        memcpy(um_queue[idx].payload, resp, sizeof(resp));
        um_queue[idx].size = (uint32_t)sizeof(resp);
    } else if (strcmp(method, "FriendMessages.SendMessage#1") == 0) {
        /* SendFriendMessageResponse { server_timestamp=1700000200 } */
        static const uint8_t resp[] = { 0x10, 0xc8, 0xc4, 0xd8, 0xaa, 0x06 };
        memcpy(um_queue[idx].payload, resp, sizeof(resp));
        um_queue[idx].size = (uint32_t)sizeof(resp);
    } else if (strcmp(method, "Player.GetPerFriendPreferences#1") == 0
               || strcmp(method, "Player.SetPerFriendPreferences#1") == 0) {
        um_queue[idx].size = 0;
    } else {
        um_queue[idx].size = 0;
    }
    return h;
}

static bool um_get_info(void *self, uint64_t h, uint32_t *size, uint32_t *eresult) {
    (void)self;
    for (int i = 0; i < um_queue_len; ++i) {
        if (um_queue[i].handle == h) {
            if (size) *size = um_queue[i].size;
            if (eresult) *eresult = 1;
            return true;
        }
    }
    return false;
}

static bool um_get_data(void *self, uint64_t h, void *buf, uint32_t size, bool auto_release) {
    (void)self; (void)auto_release;
    for (int i = 0; i < um_queue_len; ++i) {
        if (um_queue[i].handle == h) {
            uint32_t n = size < um_queue[i].size ? size : um_queue[i].size;
            memcpy(buf, um_queue[i].payload, n);
            return true;
        }
    }
    return false;
}

static bool um_release(void *self, uint64_t h) { (void)self; (void)h; return true; }
static bool um_send_notification(void *self, const char *method, const void *buf, uint32_t size) {
    (void)self; (void)method; (void)buf; (void)size;
    return true;
}

static void *get_friends_iface(void *self, int32_t u, int32_t p, const char *v) {
    (void)self; (void)u; (void)p;
    return strcmp(v, "SteamFriends017") == 0 ? &s_friends : 0;
}
static void *get_utils_iface(void *self, int32_t p, const char *v) {
    (void)self; (void)p;
    return strcmp(v, "SteamUtils010") == 0 ? &s_utils : 0;
}
static void *get_generic_iface(void *self, int32_t u, int32_t p, const char *v) {
    (void)self; (void)u; (void)p;
    return strcmp(v, "STEAMUNIFIEDMESSAGES_INTERFACE_VERSION001") == 0 ? &s_unified : 0;
}
static void *get_cfriends(void *self, int32_t u, int32_t p, const char *v) {
    (void)self; (void)u; (void)p;
    return strcmp(v, "CLIENTFRIENDS_INTERFACE_VERSION001") == 0 ? &s_cfriends : 0;
}
static void *get_cmatch(void *self, int32_t u, int32_t p, const char *v) {
    (void)self; (void)u; (void)p;
    return strcmp(v, "CLIENTMATCHMAKING_INTERFACE_VERSION001") == 0 ? &s_cmatch : 0;
}

static uint8_t chat_cb_payload[12];
static uint8_t um_cb_payload[24];

SOCIAL_EXPORT bool Steam_BGetCallback(int32_t pipe, CallbackMsg *out) {
    (void)pipe;
    for (int i = 0; i < um_queue_len; ++i) {
        if (um_queue[i].ready) {
            um_queue[i].ready = false;
            uint32_t eresult = 1;
            memcpy(um_cb_payload, &um_queue[i].handle, 8);
            memcpy(um_cb_payload + 8, &um_queue[i].context, 8);
            memcpy(um_cb_payload + 16, &eresult, 4);
            memcpy(um_cb_payload + 20, &um_queue[i].size, 4);
            out->h_steam_user = 1;
            out->i_callback = 2501;
            out->pub_param = um_cb_payload;
            out->cub_param = 24;
            return true;
        }
    }
    if (cb_sent == 0 && listen_enabled) {
        cb_sent = 1;
        uint64_t fid = 76561198000000001ULL;
        int32_t mid = 0;
        memcpy(chat_cb_payload, &fid, 8);
        memcpy(chat_cb_payload + 8, &mid, 4);
        out->h_steam_user = 1;
        out->i_callback = 343;
        out->pub_param = chat_cb_payload;
        out->cub_param = 12;
        return true;
    }
    return false;
}

SOCIAL_EXPORT void Steam_FreeLastCallback(int32_t pipe) { (void)pipe; }

SOCIAL_EXPORT void *CreateInterface(const char *version, int *result) {
    client_table[8] = (void *)get_friends_iface;
    client_table[9] = (void *)get_utils_iface;
    client_table[12] = (void *)get_generic_iface;

    unified_table[0] = (void *)um_send_method;
    unified_table[1] = (void *)um_get_info;
    unified_table[2] = (void *)um_get_data;
    unified_table[3] = (void *)um_release;
    unified_table[4] = (void *)um_send_notification;
    s_unified.vtable = unified_table;

    friends_table[0] = (void *)f_persona_name;
    friends_table[2] = (void *)f_persona_state;
    friends_table[3] = (void *)f_friend_count;
    friends_table[4] = (void *)f_friend_by_index;
    friends_table[6] = (void *)f_friend_state;
    friends_table[7] = (void *)f_friend_name;
    friends_table[8] = (void *)f_friend_game;
    friends_table[11] = (void *)f_player_nickname;
    friends_table[35] = (void *)f_avatar;
    friends_table[64] = (void *)f_set_listen;
    friends_table[65] = (void *)f_reply;
    friends_table[66] = (void *)f_get_friend_msg;
    s_friends.vtable = friends_table;

    utils_table[5] = (void *)u_image_size;
    utils_table[6] = (void *)u_image_rgba;
    s_utils.vtable = utils_table;

    cfriends_table[0] = (void *)CFRIENDS_RTTI;
    cfriends_table[1 + 5] = (void *)cf_set_persona_state;
    cfriends_table[1 + 24] = (void *)cf_extra_info;
    cfriends_table[1 + 53] = (void *)cf_chat_count;
    cfriends_table[1 + 54] = (void *)cf_chat_msg;
    cfriends_table[1 + 55] = (void *)cf_send_msg;
    cfriends_table[1 + 93] = (void *)cf_rp_get;
    cfriends_table[1 + 94] = (void *)cf_rp_count;
    cfriends_table[1 + 95] = (void *)cf_rp_key;
    cfriends_table[1 + 96] = (void *)cf_rp_req;
    cfriends_table[1 + 193] = (void *)cf_notify_server;
    cfriends_table[1 + 194] = (void *)cf_notify_lobby;
    cfriends_table[1 + 195] = (void *)cf_notify_rp;
    cfriends_table[1 + 215] = (void *)cf_invite_game;
    cfriends_table[1 + 225] = (void *)cf_off_cnt;
    cfriends_table[1 + 226] = (void *)cf_off_friend;
    cfriends_table[1 + 227] = (void *)cf_off_clear;
    s_cfriends.vtable = cfriends_table + 1;

    cmatch_table[0] = (void *)CMATCH_RTTI;
    cmatch_table[1 + 16] = (void *)cm_invite_lobby;
    s_cmatch.vtable = cmatch_table + 1;

    engine_table[13] = (void *)get_cfriends;
    engine_table[16] = (void *)get_cmatch;
    s_engine.vtable = engine_table;

    if (strcmp(version, "CLIENTENGINE_INTERFACE_VERSION005") == 0) {
        if (result) *result = 0;
        return &s_engine;
    }
    return CreateOwnershipInterface(version, result);
}
