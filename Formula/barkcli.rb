class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.82"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.82/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "f0b6bcbf8f09cf4ea54bb4e90a20073bf7062f378c4ce5e2eaf26a73122c2536"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.82/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "c2b271986e6d19d1077b521a50f7abcc3abe7010c7c4fca1c743503b40dfb2c1"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.82/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "18de4c494f850e2504f79567859a554c8d00ff3512c0380648c2f627f95fdea0"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.82/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "04e67f994edd2af449d4c7e10ff479d6edd91e53268fd9d96120b5eb59243e43"
    end
  end

  def install
    bin.install "barkcli"
  end

  test do
    system "#{bin}/barkcli", "--version"
  end

  livecheck do
    url :stable
    regex(/^v?(d+(?:.d+)+)$/i)
  end
end
