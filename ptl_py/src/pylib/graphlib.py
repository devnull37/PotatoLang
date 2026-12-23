"""Topological sorting."""

__all__ = ['TopologicalSorter', 'CycleError']

_PASSED_OUT = -1
_DONE = -2


class CycleError(ValueError):
    pass


class _Node:
    def __init__(self, node):
        self.node = node
        self.waiting = 0
        self.successors = []


class TopologicalSorter:
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self, graph=None):
        self._nodes = {}
        self._ready = None
        self._passed_out = 0
        self._finished = 0
        if graph is not None:
            for node, predecessors in graph.items():
                self.add(node, *predecessors)

    def __bool__(self):
        return self.is_active()

    def _node(self, node):
        found = self._nodes.get(node)
        if found is None:
            found = self._nodes[node] = _Node(node)
        return found

    def add(self, node, *predecessors):
        if self._ready is not None:
            raise ValueError('Nodes cannot be added after a call to prepare()')
        info = self._node(node)
        info.waiting += len(predecessors)
        for predecessor in predecessors:
            self._node(predecessor).successors.append(node)

    def prepare(self):
        if self._ready is not None:
            raise ValueError('cannot prepare() more than once')
        self._ready = [n for n, info in self._nodes.items() if not info.waiting]
        cycle = self._find_cycle()
        if cycle:
            raise CycleError('nodes are in a cycle', cycle)

    def _find_cycle(self):
        nodes = self._nodes
        seen = set()
        for start in nodes:
            if start in seen:
                continue
            seen.add(start)
            path = [start]
            depth = {start: 0}
            pending = [iter(nodes[start].successors)]
            while pending:
                for successor in pending[-1]:
                    if successor in depth:
                        return path[depth[successor]:] + [successor]
                    if successor not in seen:
                        seen.add(successor)
                        depth[successor] = len(path)
                        path.append(successor)
                        pending.append(iter(nodes[successor].successors))
                        break
                else:
                    pending.pop()
                    del depth[path.pop()]
        return None

    def get_ready(self):
        if self._ready is None:
            raise ValueError('prepare() must be called first')
        result = tuple(self._ready)
        nodes = self._nodes
        for node in result:
            nodes[node].waiting = _PASSED_OUT
        self._ready.clear()
        self._passed_out += len(result)
        return result

    def is_active(self):
        if self._ready is None:
            raise ValueError('prepare() must be called first')
        return self._finished < self._passed_out or bool(self._ready)

    def done(self, *nodes):
        if self._ready is None:
            raise ValueError('prepare() must be called first')
        known = self._nodes
        for node in nodes:
            info = known.get(node)
            if info is None:
                raise ValueError('node %r was not added using add()' % (node,))
            state = info.waiting
            if state != _PASSED_OUT:
                if state >= 0:
                    raise ValueError('node %r was not passed out (still not ready)' % (node,))
                raise ValueError('node %r was already marked done' % (node,))
            info.waiting = _DONE
            for successor in info.successors:
                other = known[successor]
                other.waiting -= 1
                if not other.waiting:
                    self._ready.append(successor)
            self._finished += 1

    def static_order(self):
        self.prepare()
        while self.is_active():
            group = self.get_ready()
            yield from group
            self.done(*group)
