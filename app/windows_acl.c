#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0601
#endif
#include <windows.h>
#include <aclapi.h>

int vouy_private_handle(HANDLE handle) {
    HANDLE token;
    DWORD size;
    union { TOKEN_USER user; BYTE bytes[sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE]; } identity;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return 0;
    BOOL ok = GetTokenInformation(token, TokenUser, &identity, sizeof(identity), &size);
    CloseHandle(token);
    if (!ok) return 0;

    PSECURITY_DESCRIPTOR sd = NULL;
    PSID owner = NULL;
    PACL acl = NULL;
    SECURITY_INFORMATION info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    if (GetSecurityInfo(handle, SE_FILE_OBJECT, info, &owner, NULL, &acl, NULL, &sd) != ERROR_SUCCESS) {
        HANDLE read = ReOpenFile(handle, READ_CONTROL, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                 FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
        if (read == INVALID_HANDLE_VALUE) return 0;
        DWORD status = GetSecurityInfo(read, SE_FILE_OBJECT, info, &owner, NULL, &acl, NULL, &sd);
        CloseHandle(read);
        if (status != ERROR_SUCCESS) return 0;
    }
    PSID user = identity.user.User.Sid;
    ok = acl && owner && (EqualSid(owner, user) || IsWellKnownSid(owner, WinBuiltinAdministratorsSid));
    for (DWORD i = 0; ok && i < acl->AceCount; ++i) {
        ACCESS_ALLOWED_ACE *ace = NULL;
        if (!GetAce(acl, i, (void **)&ace)) { ok = FALSE; break; }
        if ((ace->Header.AceFlags & INHERIT_ONLY_ACE) || ace->Header.AceType == ACCESS_DENIED_ACE_TYPE) continue;
        if (ace->Header.AceType != ACCESS_ALLOWED_ACE_TYPE) { ok = FALSE; break; }
        PSID sid = &ace->SidStart;
        ok = EqualSid(sid, user) || IsWellKnownSid(sid, WinLocalSystemSid) || IsWellKnownSid(sid, WinBuiltinAdministratorsSid);
    }
    LocalFree(sd);
    return ok;
}
