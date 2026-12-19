//! Cycles in a graph given as the list of successors of every node.

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Unseen,
    OnPath,
    Finished,
}

/// A path that leads from a node back to itself, the node repeated at the
/// end, or `None` if the graph has no cycle. Searches from node 0 first.
pub fn find(successors: &[Vec<usize>]) -> Option<Vec<usize>> {
    let mut state = vec![State::Unseen; successors.len()];
    for start in 0..successors.len() {
        if state[start] != State::Unseen {
            continue;
        }
        state[start] = State::OnPath;
        // Each node on the path with the index of its next successor to visit.
        let mut path = vec![(start, 0)];
        while let Some((node, next)) = path.last_mut() {
            let node = *node;
            let Some(&successor) = successors[node].get(*next) else {
                state[node] = State::Finished;
                path.pop();
                continue;
            };
            *next += 1;
            match state.get(successor) {
                Some(State::Unseen) => {
                    state[successor] = State::OnPath;
                    path.push((successor, 0));
                }
                Some(State::OnPath) => {
                    let begin = path.iter().position(|&(on_path, _)| on_path == successor)?;
                    let mut cycle: Vec<usize> = path[begin..].iter().map(|&(at, _)| at).collect();
                    cycle.push(successor);
                    return Some(cycle);
                }
                Some(State::Finished) | None => {}
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acyclic_graph_with_shared_nodes_has_none() {
        assert_eq!(find(&[vec![1, 2], vec![3], vec![3], vec![]]), None);
        assert_eq!(find(&[]), None);
    }

    #[test]
    fn cycle_is_returned_from_where_it_starts() {
        assert_eq!(find(&[vec![1], vec![2], vec![3], vec![1]]), Some(vec![1, 2, 3, 1]));
        assert_eq!(find(&[vec![1], vec![0]]), Some(vec![0, 1, 0]));
    }

    #[test]
    fn self_reference_is_a_cycle_of_one() {
        assert_eq!(find(&[vec![1], vec![1]]), Some(vec![1, 1]));
    }

    #[test]
    fn cycle_out_of_reach_of_node_0_is_found_too() {
        assert_eq!(find(&[vec![], vec![2], vec![1]]), Some(vec![1, 2, 1]));
    }

    #[test]
    fn long_chain_does_not_exhaust_the_stack() {
        let mut chain: Vec<Vec<usize>> = (1..200_000).map(|next| vec![next]).collect();
        chain.push(vec![]);
        assert_eq!(find(&chain), None);
    }
}
