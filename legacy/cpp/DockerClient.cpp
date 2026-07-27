#include "DockerClient.h"

#include <windows.h>
#include <winhttp.h>

#include <nlohmann/json.hpp>

#pragma comment(lib, "winhttp.lib")

using json = nlohmann::json;

namespace docker {
namespace {

// RAII para HINTERNET.
class WinHttpHandle {
public:
    WinHttpHandle() = default;
    explicit WinHttpHandle(HINTERNET h) : h_(h) {}
    ~WinHttpHandle() { if (h_) WinHttpCloseHandle(h_); }
    WinHttpHandle(const WinHttpHandle&) = delete;
    WinHttpHandle& operator=(const WinHttpHandle&) = delete;
    WinHttpHandle(WinHttpHandle&& o) noexcept : h_(o.h_) { o.h_ = nullptr; }
    operator HINTERNET() const { return h_; }
    explicit operator bool() const { return h_ != nullptr; }
private:
    HINTERNET h_ = nullptr;
};

std::wstring Widen(const std::string& s) {
    if (s.empty()) return std::wstring();
    int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), (int)s.size(), nullptr, 0);
    std::wstring w(n, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), (int)s.size(), w.data(), n);
    return w;
}

std::string Narrow(const std::wstring& w) {
    if (w.empty()) return std::string();
    int n = WideCharToMultiByte(CP_UTF8, 0, w.data(), (int)w.size(), nullptr, 0, nullptr, nullptr);
    std::string s(n, '\0');
    WideCharToMultiByte(CP_UTF8, 0, w.data(), (int)w.size(), s.data(), n, nullptr, nullptr);
    return s;
}

std::string LastError(const char* what) {
    DWORD code = GetLastError();
    LPWSTR buf = nullptr;
    DWORD len = FormatMessageW(
        FORMAT_MESSAGE_ALLOCATE_BUFFER | FORMAT_MESSAGE_FROM_SYSTEM |
            FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS,
        GetModuleHandleW(L"winhttp.dll"), code, 0, (LPWSTR)&buf, 0, nullptr);
    std::string msg = std::string(what) + " (0x" + [code] {
        char h[16];
        sprintf_s(h, "%08lX", code);
        return std::string(h);
    }() + ")";
    if (len && buf) {
        msg += ": " + Narrow(std::wstring(buf, len));
        LocalFree(buf);
    }
    return msg;
}

} // namespace

DockerClient::DockerClient(const std::string& endpoint) {
    std::string ep = endpoint;
    if (auto p = ep.find("://"); p != std::string::npos) ep = ep.substr(p + 3);

    std::string host = ep;
    if (auto c = ep.rfind(':'); c != std::string::npos) {
        host = ep.substr(0, c);
        try {
            port_ = static_cast<uint16_t>(std::stoi(ep.substr(c + 1)));
        } catch (...) {
            port_ = 2375;
        }
    }
    if (host.empty()) host = "localhost";
    host_ = Widen(host);
}

HttpResponse DockerClient::Request(const std::wstring& method, const std::wstring& path,
                                   const std::string& body, const std::wstring& contentType) {
    WinHttpHandle session(WinHttpOpen(L"docker-manager/0.1",
                                      WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                                      WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0));
    if (!session) throw DockerError(LastError("WinHttpOpen"));

    WinHttpHandle connect(WinHttpConnect(session, host_.c_str(), port_, 0));
    if (!connect) throw DockerError(LastError("WinHttpConnect"));

    // Sem TLS: o daemon exposto em :2375 fala HTTP puro.
    WinHttpHandle request(WinHttpOpenRequest(connect, method.c_str(), path.c_str(), nullptr,
                                             WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, 0));
    if (!request) throw DockerError(LastError("WinHttpOpenRequest"));

    std::wstring headers;
    if (!body.empty()) headers = L"Content-Type: " + contentType;

    if (!WinHttpSendRequest(request,
                            headers.empty() ? WINHTTP_NO_ADDITIONAL_HEADERS : headers.c_str(),
                            headers.empty() ? 0 : (DWORD)-1,
                            body.empty() ? WINHTTP_NO_REQUEST_DATA : (LPVOID)body.data(),
                            (DWORD)body.size(), (DWORD)body.size(), 0)) {
        throw DockerError(LastError("WinHttpSendRequest"));
    }
    if (!WinHttpReceiveResponse(request, nullptr)) {
        throw DockerError(LastError("WinHttpReceiveResponse"));
    }

    DWORD status = 0, size = sizeof(status);
    WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                        WINHTTP_HEADER_NAME_BY_INDEX, &status, &size, WINHTTP_NO_HEADER_INDEX);

    std::string out;
    for (;;) {
        DWORD avail = 0;
        if (!WinHttpQueryDataAvailable(request, &avail) || avail == 0) break;
        std::string chunk(avail, '\0');
        DWORD read = 0;
        if (!WinHttpReadData(request, chunk.data(), avail, &read)) break;
        chunk.resize(read);
        out += chunk;
    }

    return HttpResponse{static_cast<unsigned int>(status), std::move(out)};
}

EngineInfo DockerClient::TestConnection() {
    auto r = Request(L"GET", L"/version");
    if (r.status / 100 != 2)
        throw DockerError("GET /version -> HTTP " + std::to_string(r.status) + ": " + r.body);

    auto j = json::parse(r.body);
    EngineInfo info;
    info.version = j.value("Version", "");
    info.apiVersion = j.value("ApiVersion", "");
    info.os = j.value("Os", "");
    info.arch = j.value("Arch", "");
    info.kernelVersion = j.value("KernelVersion", "");
    return info;
}

std::vector<ContainerInfo> DockerClient::ListContainers(bool all) {
    std::wstring path = L"/containers/json";
    if (all) path += L"?all=1";

    auto r = Request(L"GET", path);
    if (r.status / 100 != 2)
        throw DockerError("GET /containers/json -> HTTP " + std::to_string(r.status) + ": " + r.body);

    auto j = json::parse(r.body);
    std::vector<ContainerInfo> out;
    out.reserve(j.size());

    for (const auto& c : j) {
        ContainerInfo ci;
        ci.id = c.value("Id", "");
        if (auto it = c.find("Names"); it != c.end() && !it->empty()) {
            std::string n = it->front().get<std::string>();
            if (!n.empty() && n.front() == '/') n.erase(0, 1);
            ci.name = n;
        }
        ci.image = c.value("Image", "");
        ci.state = c.value("State", "");
        ci.status = c.value("Status", "");
        ci.created = c.value("Created", static_cast<int64_t>(0));

        if (auto it = c.find("Ports"); it != c.end()) {
            for (const auto& p : *it) {
                std::string proto = p.value("Type", "tcp");
                if (p.contains("PublicPort")) {
                    ci.ports.push_back(p.value("IP", "") + ":" +
                                       std::to_string(p.value("PublicPort", 0)) + "->" +
                                       std::to_string(p.value("PrivatePort", 0)) + "/" + proto);
                } else {
                    ci.ports.push_back(std::to_string(p.value("PrivatePort", 0)) + "/" + proto);
                }
            }
        }
        out.push_back(std::move(ci));
    }
    return out;
}

void DockerClient::ContainerAction(const std::string& id, const std::string& action) {
    std::wstring path = L"/containers/" + Widen(id) + L"/" + Widen(action);
    auto r = Request(L"POST", path);
    if (r.status / 100 != 2)
        throw DockerError("POST " + Narrow(path) + " -> HTTP " + std::to_string(r.status) + ": " + r.body);
}

void DockerClient::RemoveContainer(const std::string& id, bool force) {
    std::wstring path = L"/containers/" + Widen(id);
    if (force) path += L"?force=true";
    auto r = Request(L"DELETE", path);
    if (r.status / 100 != 2)
        throw DockerError("DELETE " + Narrow(path) + " -> HTTP " + std::to_string(r.status) + ": " + r.body);
}

} // namespace docker
