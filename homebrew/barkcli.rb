class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.112"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.112/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "2baa9aae18b1be1bd060b9fc5ebbbd44d7f1d09ab818eb02bc2d6aa33b1ba3c4"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.112/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "9a906394ab30c8ab07cf3fc9a3f24f3b6c2b3af930f951d0a820ade37c1ab1c6"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.112/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "dd62c95d1eacbd3c1352ff1ac1c14ce53954e26a8adb5d8a6934418be826ef03"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.112/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "59117848c814fe3024f129d0a8a7b372ea763ea341e34fb162679628173100f7"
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
