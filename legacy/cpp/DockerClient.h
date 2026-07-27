#pragma once
//
// Cliente da Docker Engine API (REST) sobre WinHTTP. Independente do WinUI —
// pode ser exercitado em testes de console. Porta do antigo módulo Rust
// (ver reference/docker.rs) para o mapeamento completo de endpoints.
//
// Conexão: HTTP simples sobre TCP (ex.: tcp://localhost:2375, Docker no WSL).
// (npipe/unix-socket não são suportados por WinHTTP — ficam para depois.)
//
#include <cstdint>
#include <stdexcept>
#include <string>
#include <vector>

namespace docker {

struct EngineInfo {
    std::string version;
    std::string apiVersion;
    std::string os;
    std::string arch;
    std::string kernelVersion;
};

struct ContainerInfo {
    std::string id;
    std::string name;
    std::string image;
    std::string state;   // running | exited | paused | ...
    std::string status;  // texto humano ("Up 3 hours")
    std::vector<std::string> ports;
    int64_t created = 0; // epoch seconds
};

struct HttpResponse {
    unsigned int status = 0;
    std::string body;
};

// Falhas (rede, HTTP não-2xx, JSON inválido) são reportadas por exceção, com
// mensagem legível para a UI.
class DockerError : public std::runtime_error {
public:
    explicit DockerError(const std::string& msg) : std::runtime_error(msg) {}
};

class DockerClient {
public:
    // endpoint: "tcp://host:port" ou "http://host:port". Default localhost:2375.
    explicit DockerClient(const std::string& endpoint = "tcp://localhost:2375");

    // GET /version — também serve de teste de conexão.
    EngineInfo TestConnection();

    // GET /containers/json (all=1 inclui parados).
    std::vector<ContainerInfo> ListContainers(bool all = true);

    // POST /containers/{id}/{action} — start|stop|restart|pause|unpause|kill.
    void ContainerAction(const std::string& id, const std::string& action);

    // DELETE /containers/{id} (force remove mesmo rodando).
    void RemoveContainer(const std::string& id, bool force);

private:
    std::wstring host_;
    uint16_t port_ = 2375;

    HttpResponse Request(const std::wstring& method,
                         const std::wstring& path,
                         const std::string& body = std::string(),
                         const std::wstring& contentType = L"application/json");
};

} // namespace docker
