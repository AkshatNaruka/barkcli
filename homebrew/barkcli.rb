class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.94"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.94/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "5a19dff1d6e0addf05b0658ab70b609b68358f2f0d9674d801c5c4bbde73106f"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.94/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "f0285c32937354c504ed34196699c4df8fbcf8ea654cd79f28d913f8ac657c69"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.94/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "ba7eb898382f8eb917b9266ab1b65924ea2d20c8b2201e48dfa990e8726f7d16"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.94/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "afb3fe918bc84ceaca00274832404ee59c0c38160b406934ea55a8e57fce1de1"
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
