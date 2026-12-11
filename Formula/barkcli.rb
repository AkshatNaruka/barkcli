class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.90"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.90/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "5d5b2fd89ee166980e728aaeb76e47944e9317f416276926924ca3e121fe2889"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.90/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "c86369693e4aa679fd6b53263b125f8c385ab627296d8463d6ce87ca68068280"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.90/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "beed4727b118f07ea92455ae9e1e1953fdec1a7a1387c8eb7514a379a0a02cb9"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.90/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "a0f4380aa1c78ee15c3e677b181415a557848c226942b95d8bc908c6a97d8667"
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
