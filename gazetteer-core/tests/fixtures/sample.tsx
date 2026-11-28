// TSX sample fixture
import React from 'react';

interface ButtonProps {
    label: string;
    onClick: () => void;
}

function Button({ label, onClick }: ButtonProps) {
    return <button onClick={onClick}>{label}</button>;
}

class App extends React.Component {
    render() {
        return <Button label="Click me" onClick={() => {}} />;
    }
}

export default App;
