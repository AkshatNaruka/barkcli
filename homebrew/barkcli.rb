class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.116"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.116/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "bec7df6499325df386d0429fe2659bb4a581a5ddc6e3fc2691d821a740636371"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.116/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "c90663977d4fc712803205ce53158e501fd193a2c24227751d3b9cb9de4ac5fc"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.116/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "3df98a2fb5bdb040c24ce65c0cd68b56131e6652507a2c5eec5352100ed25e1a"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.116/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "7b44d754477f669f2d96c2593a3b98f99fe3130918f6b3d0657ac832ccc9083a"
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
