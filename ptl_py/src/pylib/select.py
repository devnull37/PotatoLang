"""Waiting for I/O. Only timed waits work: there is no socket in the sandbox."""
import time

__all__ = ['select', 'poll', 'epoll', 'error']

error = OSError
POLLIN, POLLPRI, POLLOUT, POLLERR, POLLHUP, POLLNVAL, POLLRDHUP = 1, 2, 4, 8, 16, 32, 0x2000
EPOLLIN, EPOLLPRI, EPOLLOUT, EPOLLERR, EPOLLHUP, EPOLLRDHUP, EPOLLONESHOT, EPOLLET = 1, 2, 4, 8, 16, 0x2000, 1 << 30, 1 << 31
PIPE_BUF = 4096


def _need_network():
    import socket
    raise OSError('sockets are not available in the sandbox')


def select(rlist, wlist, xlist, timeout=None):
    if rlist or wlist or xlist or timeout is None:
        _need_network()
    time.sleep(timeout)
    return [], [], []


def poll():
    _need_network()


def epoll(sizehint=-1, flags=0):
    _need_network()
