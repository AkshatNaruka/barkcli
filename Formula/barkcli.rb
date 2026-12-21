class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.115"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.115/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "04a963ed3d37858dc35195ea517c01e78a7d6c00ae2bc302e5faa1669f5d50a7"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.115/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "9438ac63232abc306883d1967863b55085d2b5cb205ebaadfcd6fa2c4c56f8fa"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.115/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "7713214ee5ae89df9a632a37aa3c166927d6d6c2a13410259470788637af8d76"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.115/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "78606a9730d1aef9748cc6ba4d196b6ba50acd267313a688628cb31127f4bc1e"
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
