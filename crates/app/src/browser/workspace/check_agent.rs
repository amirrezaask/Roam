use super::*;
impl super::check::Check {
    pub(super) fn exercise_agents(&mut self, s: &mut Window, tx: &mut Tx) -> bool {
        let a = 1;
        let b = 2;
        let probe = |id, code| s.engine.agent_probe(id, code);
        let step = self.step;
        if !match step {
            0 | 1 => {
                s.agent_split(false, "", tx);
                assert_eq!(s.focused_kind(), PaneKind::Agent);
                true
            }
            2 => {
                probe(a, 0)
                    && probe(b, 0)
                    && probe(b, 28)
                    && probe(b, 29)
                    && probe(b, 30)
                    && probe(b, 31)
                    && probe(a, 25)
            }
            3 => probe(a, 26) && probe(a, 10),
            4 => probe(a, 1) && probe(b, 11),
            5 => probe(b, 1) && probe(a, 1) && probe(b, 21),
            6 => !s.engine.agent_busy(b) && probe(b, 19) && probe(a, 20),
            7 => !s.engine.agent_busy(a) && probe(b, 27) && probe(a, 12),
            8 => probe(a, 9) && probe(a, 13),
            9 => probe(a, 5) && probe(a, 14),
            10 => probe(a, 8) && probe(a, 7) && probe(b, 15),
            11 => !s.engine.agent_busy(b) && probe(b, 7) && probe(b, 22),
            12 => probe(3, 4) && probe(a, 16),
            13 => {
                if !probe(a, 2) {
                    return false;
                }
                s.engine.agent_command(a, 134);
                true
            }
            14 => !probe(a, 6) && probe(a, 23),
            15 => probe(a, 6) && probe(a, 2) && probe(a, 26) && probe(b, 12),
            16 => {
                if !s.engine.agent_busy(b) {
                    return false;
                }
                s.request_quit(tx);
                assert!(s.ws.confirming_quit);
                s.engine.cancel_test_quit();
                true
            }
            17 => {
                if s.ws.confirming_quit {
                    return false;
                }
                s.engine.agent_command(b, 137);
                true
            }
            18 => !s.engine.agent_busy(b) && probe(b, 8) && probe(b, 17),
            19 => probe(b, 3) && probe(b, 24),
            20 => probe(a, 0) && probe(a, 2) && probe(a, 26) && probe(a, 12),
            21 => {
                if !s.engine.agent_busy(a) {
                    return false;
                }
                s.request_quit(tx);
                assert!(s.ws.confirming_quit);
                s.command(75, tx);
                println!(
                    "M11 verified native agents, concurrent approvals, steering, queue, subagent, independent drafts, recovery and quit"
                );
                true
            }
            _ => return false,
        } {
            return false;
        }
        eprintln!("M11 step {step}");
        self.step += 1;
        self.after = Instant::now() + std::time::Duration::from_millis(220);
        true
    }
}
