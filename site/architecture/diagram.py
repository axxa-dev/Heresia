"""Compile diagram layouts, adapted from the sibling project at f4114f13c584f5808e41d7d26e5a7f6109a61b58 (Apache-2.0)."""
from collections import defaultdict
from functools import cache


def dependency_layers(cards, pairs):
    """The cover graph of the dependency order, with mutual dependencies kept in one layer.

    A shortcut is removed only if another path preserves reachability. An irreducible
    edge may still span layers; the viewer passes it through only the inter-layer gutters.
    """
    outgoing = {node: set() for node in cards}
    for a, b in pairs:
        outgoing[a].add(b)

    def reachable(start):
        seen, pending = set(), [start]
        while pending:
            node = pending.pop()
            if node not in seen:
                seen.add(node)
                pending.extend(outgoing[node] - seen)
        return seen

    closure = {node: reachable(node) for node in cards}
    order = {node: i for i, node in enumerate(cards)}
    component = {
        node: min((other for other in closure[node] if node in closure[other]), key=order.__getitem__)
        for node in cards
    }
    condensed = {root: set() for root in component.values()}
    for a, b in pairs:
        start, end = component[a], component[b]
        if start != end:
            condensed[start].add(end)
    cover = {(a, b) for a, targets in condensed.items() for b in targets
             if not any(b in closure[via] for via in targets - {b})}
    reduced = [i for i, (a, b) in enumerate(pairs) if (component[a], component[b]) in cover]
    feedback = [i for i, (a, b) in enumerate(pairs) if component[a] == component[b]]

    @cache
    def distance(root):
        return max((1 + distance(other) for other in condensed[root]), default=0)

    far = max((distance(root) for root in condensed), default=0)
    ranks = {node: far - distance(component[node]) for node in cards}
    layers = [[node for node in cards if ranks[node] == rank] for rank in range(far + 1)]
    previous = defaultdict(list)
    for i in reduced:
        a, b = pairs[i]
        previous[b].append(a)
    positions = {}
    for layer in layers:
        def order_in_layer(node):
            parents = previous[node]
            return (sum(positions[p] for p in parents)/len(parents), order[node]) if parents else (1, order[node])
        layer.sort(key=order_in_layer)
        positions.update((node, (i+.5)/len(layer)) for i, node in enumerate(layer))
    return layers, reduced, feedback


def compile_diagrams(nodes, links, boards):
    """Project Floorplan's hierarchy once, including exact edges for later inspection."""
    items = {'n:'+node['id']: node for node in nodes}
    parent = {key: 'n:'+node['parent'] if node['parent'] else 'root' for key, node in items.items()}
    children = defaultdict(list)
    for key, owner in parent.items():
        children[owner].append(key)

    @cache
    def chain(item):
        return (item,) if item == 'root' else (item, *chain(parent[item]))

    diagram = {}
    ambient = [i for i, link in enumerate(links) if 'board' not in link and not link['structural']]
    explicit = defaultdict(list)
    for i, link in enumerate(links):
        if 'board' in link:
            explicit[link['board']].append(i)
    for container in dict.fromkeys((*boards, *children)):
        direct = container in boards
        visible = boards[container]['cards'] if direct else children[container]
        cards, ancestors = set(visible), set(chain(container))
        related = {}
        grouped = defaultdict(list)

        def project(item, link):
            for step in chain(item):
                if step in cards:
                    return step, None
                if step == container:
                    return None, None
            if item in ancestors:
                return None, None
            if link['labels'][0] == 'Depends on' and items[item].get('evidenceKind') == 'Crate':
                return None, item  # the dependency belongs to the crate, not its enclosing system
            lineage = chain(item)
            nearest = next(i for i, step in enumerate(lineage) if step in ancestors)
            return None, lineage[nearest - 1]

        def connector(side, item):
            key = f'x:{side}:{item}'
            if key in related or len(related) < 3:
                related[key] = item
                return key
            return None

        for i in explicit[container] or ambient:
            link = links[i]
            if direct:
                a, b = link['a'], link['b']
                if a not in cards or b not in cards:
                    continue
            else:
                a, outside_a = project(link['a'], link)
                b, outside_b = project(link['b'], link)
                if a and outside_b:
                    b = connector('out', outside_b)
                elif b and outside_a:
                    a = connector('in', outside_a)
            if a and b and a != b:
                grouped[a, b, link['k']].append(i)
        plan = dict(cards=visible, connectors=list(related))
        if len(grouped) > 15:
            # A normal and a target-specific declaration can connect the same pair.
            # Draw them once; each declaration still has its own record in the inspector.
            merged = defaultdict(list)
            for (a, b, _kind), records in grouped.items():
                merged[a, b].extend(records)
            layers, reduced, feedback = dependency_layers([*visible, *related], list(merged))
            plan.update(layers=layers, reduced=reduced, feedback=feedback)
            plan['edges'] = [(a, b, sorted(records)) for (a, b), records in merged.items()]
        else:
            plan['edges'] = [(a, b, records) for (a, b, _kind), records in grouped.items()]
        diagram[container] = plan
    return diagram
