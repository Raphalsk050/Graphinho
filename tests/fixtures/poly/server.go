// Package server runs things.
package server

import (
	"fmt"
	cfg "example.com/app/config"
)

// MaxConn is the limit.
const MaxConn = 10

var defaultName, other = "x", 1

// Server handles requests.
type Server struct {
	Base
	Name string
	conf *cfg.Config
}

type Handler interface {
	Serve(req string) error
}

type ID int

// NewServer builds one.
func NewServer(name string) *Server {
	return &Server{Name: name}
}

func (s *Server) Start(h Handler) error {
	fmt.Println(s.Name)
	s.stop()
	return h.Serve(cfg.Load())
}

func (s Server) stop() {}
