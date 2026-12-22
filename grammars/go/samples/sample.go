// Sample Go module covering package, imports, structs, interfaces, methods, raw strings, and loops.
package service

import (
    "fmt"
    "strings"
    "time"
)

const DefaultPort = 8080
const DefaultHost = "127.0.0.1"
var globalBanner = `auto-parser go pack
lightweight tier-a symbols`

type HealthChecker interface {
    Check() bool
    Name() string
}

type Config struct {
    Host    string
    Port    int
    Timeout time.Duration
}

type Server struct {
    cfg     Config
    started bool
    hits    int
}

func NewConfig(host string, port int) Config {
    if host == "" {
        host = DefaultHost
    }
    if port <= 0 {
        port = DefaultPort
    }
    return Config{
        Host: host,
        Port: port,
    }
}

func NewServer(cfg Config) *Server {
    return &Server{
        cfg:     cfg,
        started: false,
        hits:    0,
    }
}

func (s *Server) Endpoint() string {
    return fmt.Sprintf("http://%s:%d", s.cfg.Host, s.cfg.Port)
}

func (s *Server) Start() bool {
    if s.started {
        return false
    }
    s.started = true
    return true
}

func (s *Server) Stop() bool {
    if !s.started {
        return false
    }
    s.started = false
    return true
}

func (s *Server) Check() bool {
    return s.started && s.cfg.Port > 0
}

func (s *Server) Name() string {
    return strings.TrimSpace(s.cfg.Host)
}

func (s *Server) RecordHit(weight int) int {
    if weight <= 0 {
        return s.hits
    }
    s.hits += weight
    return s.hits
}

func SumSlice(values []int) int {
    total := 0
    for i := 0; i < len(values); i++ {
        total += values[i]
    }
    return total
}

func FormatBanner(server *Server) string {
    if server == nil {
        return globalBanner
    }
    return fmt.Sprintf("%s @ %s", globalBanner, server.Endpoint())
}

func RunDemo() int {
    cfg := NewConfig(DefaultHost, DefaultPort)
    srv := NewServer(cfg)
    srv.Start()
    hits := srv.RecordHit(3)
    if !srv.Check() {
        return 1
    }
    return hits
}
