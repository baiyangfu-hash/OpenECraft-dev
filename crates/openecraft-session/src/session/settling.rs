//! What needs the files of the project folder as they are to be, before the project is left or a job rewrites the folder,
//! waits for them beside the window (roadmap 3.14): the front end asks in its frames ([`Session::settle`]) and goes on once
//! nothing is left to write or to read. Another program that writes the folder may hold a fold up for ten seconds.

use super::*;

impl Session {
    /// Whether nothing is left that the window would wait for: the folder has every committed change, and the project what
    /// another program changed there. Also where no more can be done beside the window: without a runner, after a fold
    /// or read that failed a moment ago, where the user is to answer first, on a branch, and for a session that
    /// follows a host or has lost its folder.
    pub fn is_settled(&self) -> bool {
        if self.runner.is_none() || self.guest.is_some() || self.on_branch.is_some() || self.lost || self.discarded {
            return true;
        }
        if self.files_held() {
            // A merge of git may wait for the user, one that runs is asked to stop ([`Session::wait_for_files`]).
            return self.merging.is_some();
        }
        if self.folding.is_some() || self.reading.is_some() || self.save_due || self.save_as_due.is_some() {
            return false;
        }
        if self.failed_just_now() {
            return true;
        }
        let fed = self.stored.is_none() || self.journaled == self.history.log().entries().last().map_or(0, |e| e.seq);
        fed && self.merging.is_none() && self.foreign.is_none() && !(self.unfolded_since.is_some() && self.unfolded())
    }

    /// Goes on beside the window with what [`Session::is_settled`] lacks, and gives that. An edit still open ends. Call it only
    /// where the project may change under the front end.
    pub fn settle(&mut self) -> bool {
        if self.is_settled() {
            return true;
        }
        if self.files_held() {
            return false;
        }
        self.commit(true);
        self.serve_clients(true);
        if self.stored.is_some() {
            self.feed_journal();
        }
        if self.folding.is_none() && self.foreign.is_none() && !self.is_settled() {
            self.start_save();
            self.start_save_as();
            if self.unfolded() {
                self.fold_beside();
            }
        }
        self.is_settled()
    }

    /// A fold or a read of the files failed, and it is not time for the next try: none is made on the window's thread
    /// meanwhile, which might wait for another program once more.
    pub(super) fn failed_just_now(&self) -> bool {
        self.runner.is_some() && self.fold_retry.is_some() && !self.fold_due((self.clock)())
    }
}

#[cfg(test)]
mod tests;
